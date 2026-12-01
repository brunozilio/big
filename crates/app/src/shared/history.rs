use std::collections::BTreeSet;
use std::sync::Arc;

use agent_engine::history::{History, Hit, Place, Query, Read, Reader, Session, hits_in, read_of, words_of};
use agent_engine::sessions::{Places, Prompt, Said, Told};
use database::{Conn, Value, args};

use super::Shared;
use super::sessions::rows::{self, Heard};
use crate::db::Db;
use crate::features::history::{CURRENT, ReadBy, Readers, sees};

const LISTED: i64 = 50;
const SHORTEST: usize = 8;

pub(crate) struct DbHistory {
    db: Db,
    places: Places,
    readers: ReadBy,
}

#[derive(Clone)]
struct Found {
    session: String,
    place: String,
    owner: Option<String>,
    application: Option<String>,
    updated: i64,
    title: Option<String>,
}

struct Asked {
    sql: String,
    values: Vec<Value>,
}

impl Asked {
    fn and(&mut self, text: &str, values: Vec<Value>) {
        let mut clause = String::new();
        let mut values = values.into_iter();
        for piece in text.split_inclusive('?') {
            clause.push_str(piece);
            if piece.ends_with('?')
                && let Some(value) = values.next()
            {
                self.values.push(value);
                clause.push_str(&self.values.len().to_string());
            }
        }
        self.sql.push_str(" AND ");
        self.sql.push_str(&clause);
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn pattern(word: &[char]) -> Value {
    let mut pattern = String::from("%");
    for letter in word.iter().filter(|letter| **letter != '\0') {
        if matches!(letter, '%' | '_' | '!') {
            pattern.push('!');
        }
        pattern.push(*letter);
    }
    pattern.push('%');
    Value::Text(pattern)
}

fn told(heard: &Heard) -> Told {
    Told {
        turns: heard.turns().map(|(user, text)| Said { user, text: text.to_owned() }).collect(),
        prompts: heard.prompts.iter().map(|(at_ms, text)| Prompt { at_ms: *at_ms, text: text.clone() }).collect(),
        ..Told::default()
    }
}

impl DbHistory {
    pub(crate) fn on(shared: &Shared, readers: ReadBy) -> Self {
        Self { db: shared.db.clone(), places: shared.places.clone(), readers }
    }

    fn session(&self, found: &Found) -> Session {
        Session {
            session: found.session.clone(),
            kept_in: CURRENT.to_owned(),
            title: found.title.clone(),
            cwd: Some(self.places.folder(&found.place).display().to_string()),
            updated_ms: u64::try_from(found.updated).unwrap_or(0),
        }
    }

    fn within(&self, readers: &dyn Readers, reader: &Reader) -> Result<Vec<Value>, String> {
        let known = self.db.read(|conn| {
            conn.all::<String>("SELECT DISTINCT owner FROM session_logs WHERE owner IS NOT NULL AND owner <> ''", &[])
        });
        let principal = reader.owner.as_deref().map(|owner| readers.principal(owner));
        let theirs: BTreeSet<String> = known
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(|owner| principal.as_ref() == Some(&readers.principal(owner)))
            .collect();
        Ok(theirs.into_iter().map(Value::Text).collect())
    }

    fn asked(&self, reader: &Reader, readers: Option<&dyn Readers>) -> Result<Asked, String> {
        let mut asked = Asked {
            sql: "SELECT l.session, l.place, l.owner, l.application, l.updated, s.title FROM session_logs l
                  LEFT JOIN sessions s ON s.session = l.session WHERE l.last > 0"
                .to_owned(),
            values: Vec::new(),
        };
        if let Some(readers) = readers {
            let owners = self.within(readers, reader)?;
            let slots = vec!["?"; owners.len()].join(", ");
            let listed = if owners.is_empty() { String::new() } else { format!("l.owner IN ({slots}) OR ") };
            asked.and(&format!("({listed}l.owner IS NULL)"), owners);
            let application = reader.application.clone().unwrap_or_default();
            asked.and("COALESCE(l.application, '') = ?", vec![Value::Text(application)]);
        }
        Ok(asked)
    }

    fn page(&self, asked: &Asked, after: Option<&Found>) -> Result<Vec<Found>, String> {
        let mut paged = Asked { sql: asked.sql.clone(), values: asked.values.clone() };
        if let Some(last) = after {
            let place = vec![Value::Integer(last.updated), Value::Integer(last.updated), text(&last.session)];
            paged.and("(l.updated < ? OR (l.updated = ? AND l.session > ?))", place);
        }
        let sql = format!("{} ORDER BY l.updated DESC, l.session LIMIT {LISTED}", paged.sql);
        let found = self.db.read(|conn| conn.query(&sql, &paged.values)?.iter().map(found_in).collect());
        found.map_err(|error| error.to_string())
    }

    fn each(
        &self,
        reader: &Reader,
        narrow: impl FnOnce(&mut Asked),
        see: &mut dyn FnMut(&Found) -> Result<bool, String>,
    ) -> Result<(), String> {
        let readers = self.readers.scoped();
        let mut asked = self.asked(reader, readers.as_deref())?;
        narrow(&mut asked);
        let mut after: Option<Found> = None;
        loop {
            let page = self.page(&asked, after.as_ref())?;
            let Some(last) = page.last().cloned() else { return Ok(()) };
            for found in &page {
                let theirs = readers.as_deref().is_none_or(|readers| {
                    let (owner, application) = (found.owner.as_deref(), found.application.as_deref());
                    sees(readers, reader, Some(&found.session), owner, application)
                });
                if theirs && !see(found)? {
                    return Ok(());
                }
            }
            after = Some(last);
        }
    }

    fn narrowed(&self, asked: &mut Asked, query: &Query) {
        if let Some(since) = query.since_ms.and_then(|since| i64::try_from(since).ok()) {
            asked.and("l.updated >= ?", vec![Value::Integer(since)]);
        }
        if let Some(cwd) = query.cwd.as_deref().filter(|cwd| !cwd.is_empty()) {
            let place = self.places.key(std::path::Path::new(cwd));
            asked.and("SUBSTR(l.place, 1, LENGTH(?)) = ?", vec![text(&place), text(&place)]);
        }
    }
}

fn found_in(row: &database::Row) -> database::Result<Found> {
    Ok(Found {
        session: row.get(0)?,
        place: row.get(1)?,
        owner: row.get(2)?,
        application: row.get(3)?,
        updated: row.get(4)?,
        title: row.get(5)?,
    })
}

fn heard(conn: &mut dyn Conn, session: &str) -> database::Result<Told> {
    rows::heard(conn, session).map(|heard| told(&heard))
}

impl History for DbHistory {
    fn places(&self, _reader: &Reader) -> Vec<Place> {
        Vec::new()
    }

    fn sessions(&self, reader: &Reader, query: &Query) -> Result<Vec<Session>, String> {
        let mut listed = Vec::new();
        self.each(reader, |asked| self.narrowed(asked, query), &mut |found| {
            listed.push(self.session(found));
            Ok(listed.len() < query.limit.max(1))
        })?;
        Ok(listed)
    }

    fn search(&self, reader: &Reader, query: &Query) -> Result<Vec<Hit>, String> {
        let words = words_of(&query.text);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut hits = Vec::new();
        let narrow = |asked: &mut Asked| {
            self.narrowed(asked, query);
            let like = vec!["e.said LIKE ? ESCAPE '!'"; words.len()].join(" AND ");
            let said = format!("EXISTS (SELECT 1 FROM session_entries e WHERE e.session = l.session AND {like})");
            asked.and(&said, words.iter().map(|word| pattern(word)).collect());
        };
        self.each(reader, narrow, &mut |found| {
            let told = self.db.read(|conn| heard(conn, &found.session)).map_err(|error| error.to_string())?;
            hits.extend(hits_in(&self.session(found), &told, &words));
            Ok(hits.len() < query.limit.max(1))
        })?;
        hits.truncate(query.limit.max(1));
        Ok(hits)
    }

    fn read(&self, reader: &Reader, session: &str, from: usize, count: usize) -> Result<Read, String> {
        let wanted = session.trim();
        if wanted.len() < SHORTEST {
            return Err("give the session id, or at least its first 8 characters".into());
        }
        let starts: Vec<char> = wanted.chars().collect();
        let mut seen = Vec::new();
        let narrow = |asked: &mut Asked| {
            let Value::Text(anywhere) = pattern(&starts) else { return };
            asked.and("l.session LIKE ? ESCAPE '!'", vec![Value::Text(anywhere[1..].to_owned())]);
        };
        self.each(reader, narrow, &mut |found| {
            seen.push(found.clone());
            Ok(seen.len() < 20)
        })?;
        let [found] = seen.as_slice() else {
            return Err(match seen.len() {
                0 => format!("no saved session starts with {wanted}"),
                many => format!("{many} sessions start with {wanted}; give more of the id"),
            });
        };
        let told = self.db.read(|conn| heard(conn, &found.session)).map_err(|error| error.to_string())?;
        Ok(read_of(self.session(found), &told, from, count))
    }
}

pub(crate) fn kept(shared: &Shared, readers: ReadBy) -> Arc<dyn History> {
    Arc::new(DbHistory::on(shared, readers))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_engine::sessions::{Entry, Sessions};
    use agent_engine::transcript::{Block, Message};
    use domain::SessionId;

    use super::*;
    use crate::db::testing::{Place, on_postgres};
    use crate::features::history::tests::{KEPT, Shared as Scoped, by, only_the_owner_and_its_application_are_seen};
    use crate::shared::sessions::DbSessions;

    fn rig(place: &Place) -> (DbSessions, DbHistory, ReadBy) {
        let shared = Shared::on(place.open(), Path::new("/srv/one"));
        let readers = ReadBy::default();
        (DbSessions::on(&shared), DbHistory::on(&shared, readers.clone()), readers)
    }

    fn everything(words: &str) -> Query {
        Query { text: words.into(), limit: 20, ..Query::default() }
    }

    fn a_person_never_reads_anothers(place: &Place) {
        let (store, history, readers) = rig(place);
        let cwd = Path::new("/work");
        for (session, owner, application, said) in KEPT {
            let id = SessionId(format!("{session}-12345678"));
            let id = if session == "recorded" { SessionId(session.to_owned()) } else { id };
            store.record(cwd, &id, &Entry::Prompted { at_ms: 1, prompt: said.to_owned() }).expect("prompted");
            if let Some(owner) = owner {
                let run = domain::trace::RunInfo {
                    owner: Some(owner.to_owned()),
                    application: application.map(str::to_owned),
                    ..Default::default()
                };
                store.record(cwd, &id, &Entry::Opened { at_ms: 2, run }).expect("opened");
            }
            store.flush_trace(cwd, &id);
        }
        assert_eq!(history.search(&Reader::default(), &everything("segredo")).expect("all").len(), 5);
        readers.install(Arc::new(Scoped));
        let kept = [("s-ana-chat-12345678", "ana", ""), ("s-bia-chat-12345678", "bia", ""), ("recorded", "ana", "")];
        only_the_owner_and_its_application_are_seen(&history, &kept);
        assert!(history.read(&by("ana", None), "s-ana-chat", 0, 5).is_ok());
    }

    fn what_was_said_is_found_without_accents_until_it_is_rewound(place: &Place) {
        let (store, history, _) = rig(place);
        let (cwd, id) = (Path::new("/srv/one/worktrees/a"), SessionId("0123456789ab".into()));
        let said = |texts: &[&str]| -> Vec<Message> { texts.iter().map(|text| Message::user(*text)).collect() };
        let mut all = said(&["Onde está a CONFIGURAÇÃO 100%?", "isto vai sair"]);
        store.record(cwd, &id, &Entry::Prompted { at_ms: 5, prompt: "Onde está a CONFIGURAÇÃO 100%?".into() }).expect("p");
        all.push(Message::assistant(vec![Block::Text("No gateway_b".into())]));
        store.save_for(cwd, &id, &all).expect("saved");
        let hits = history.search(&Reader::default(), &everything("configuracao onde")).expect("hits");
        assert_eq!((hits.len(), hits[0].at_ms, hits[0].turn), (1, Some(5), Some(0)));
        assert_eq!(hits[0].session.cwd.as_deref(), Some("/srv/one/worktrees/a"));
        assert_eq!(history.search(&Reader::default(), &everything("100%")).expect("hits").len(), 1);
        assert!(history.search(&Reader::default(), &everything("100_")).expect("hits").is_empty(), "no wildcards");
        assert!(history.search(&Reader::default(), &everything("gatewayXb")).expect("hits").is_empty());
        assert_eq!(history.search(&Reader::default(), &everything("sair")).expect("hits").len(), 1);
        store.save_for(cwd, &id, &all[..1]).expect("rewound");
        assert!(history.search(&Reader::default(), &everything("sair")).expect("hits").is_empty(), "rewound");
        let under = |cwd: &str| Query { cwd: Some(cwd.into()), ..everything("") };
        assert_eq!(history.sessions(&Reader::default(), &under("/srv/one/worktrees")).expect("listed").len(), 1);
        assert!(history.sessions(&Reader::default(), &under("/srv/one/other")).expect("listed").is_empty());
        let read = history.read(&Reader::default(), "01234567", 0, 5).expect("read");
        assert_eq!((read.total, read.turns[0].role), (1, "user"));
        assert!(history.read(&Reader::default(), "0123", 0, 5).is_err());
    }

    fn many_sessions_are_listed_page_by_page(place: &Place) {
        let (store, history, _) = rig(place);
        for at in 0..120 {
            let id = SessionId(format!("session-{at:04}"));
            store.save_for(Path::new("/w"), &id, &[Message::user("x")]).expect("saved");
        }
        let listed = history.sessions(&Reader::default(), &Query { limit: 100, ..Query::default() }).expect("listed");
        let unique: BTreeSet<&str> = listed.iter().map(|one| one.session.as_str()).collect();
        assert_eq!((listed.len(), unique.len()), (100, 100));
    }

    #[test]
    fn scoped() {
        a_person_never_reads_anothers(&Place::file());
    }

    #[test]
    fn found_again() {
        what_was_said_is_found_without_accents_until_it_is_rewound(&Place::file());
    }

    #[test]
    fn paged() {
        many_sessions_are_listed_page_by_page(&Place::file());
    }

    on_postgres!(
        scoped_on_postgres => a_person_never_reads_anothers,
        found_again_on_postgres => what_was_said_is_found_without_accents_until_it_is_rewound,
        paged_on_postgres => many_sessions_are_listed_page_by_page,
    );
}
