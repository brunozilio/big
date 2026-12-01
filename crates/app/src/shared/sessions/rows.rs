use agent_engine::sessions::{Entry, Places, log, scoped_id};
use agent_engine::transcript::{Message, Role};
use database::{Conn, Dialect, args};
use domain::SessionId;
use std::path::Path;

pub(crate) const PAGE: i64 = 200;
const INSERTED_AT_ONCE: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    pub session: String,
    pub former: Option<String>,
    pub place: String,
}

impl Named {
    pub(crate) fn new(places: &Places, cwd: &Path, id: &SessionId) -> Self {
        Self { session: id.0.clone(), former: None, place: places.key(cwd) }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Head {
    pub last: i64,
    pub talk: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub kind: &'static str,
    pub talk: bool,
    body: String,
    said: Option<String>,
    opened: Option<(String, String)>,
}

impl Line {
    pub(crate) fn of(entry: &Entry) -> Result<Self, String> {
        let opened = match entry {
            Entry::Opened { run, .. } => {
                Some((run.owner.clone().unwrap_or_default(), run.application.clone().unwrap_or_default()))
            }
            _ => None,
        };
        Ok(Self {
            kind: entry.kind(),
            talk: entry.is_conversation(),
            body: log::unnumbered(entry)?,
            said: said(entry),
            opened,
        })
    }

    pub(crate) fn brought(entry: &Entry) -> Result<Self, String> {
        let line = Self::of(entry)?;
        let opened = line.opened.filter(|(owner, _)| !owner.is_empty());
        Ok(Self { opened, ..line })
    }

    pub(crate) fn bytes(&self) -> usize {
        self.body.len()
    }
}

fn said(entry: &Entry) -> Option<String> {
    let text = match entry {
        Entry::Message(message) => message.text(),
        Entry::Prompted { prompt, .. } => prompt.clone(),
        _ => return None,
    };
    let folded: String = agent_engine::history::folded(&text).into_iter().filter(|c| *c != '\0').collect();
    (!folded.trim().is_empty()).then_some(folded)
}

pub(crate) fn found(conn: &mut dyn Conn, cwd: &Path, id: &SessionId) -> database::Result<Option<String>> {
    let former = scoped_id(cwd, id).0;
    conn.one(
        "SELECT session FROM session_logs WHERE session = ?1 OR former = ?2
         ORDER BY CASE WHEN former = ?2 THEN 0 ELSE 1 END LIMIT 1",
        args![id.0, former],
    )
}

pub(crate) fn head(conn: &mut dyn Conn, session: &str) -> database::Result<Option<Head>> {
    let row = conn.row("SELECT last, talk FROM session_logs WHERE session = ?1", args![session])?;
    row.map(|row| Ok(Head { last: row.get(0)?, talk: row.get(1)? })).transpose()
}

pub(crate) fn locked(conn: &mut dyn Conn, named: &Named) -> database::Result<Head> {
    let now = database::now_ms(conn)?;
    conn.execute(
        "INSERT INTO session_logs (session, former, place, updated) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
        args![named.session, named.former, named.place, now],
    )?;
    let sql = match conn.dialect() {
        Dialect::Sqlite => "SELECT last, talk FROM session_logs WHERE session = ?1",
        Dialect::Postgres => "SELECT last, talk FROM session_logs WHERE session = ?1 FOR UPDATE",
    };
    let row = conn.row(sql, args![named.session])?;
    let row = row.ok_or_else(|| database::Error::decode("the conversation's row is missing"))?;
    Ok(Head { last: row.get(0)?, talk: row.get(1)? })
}

pub(crate) fn append(conn: &mut dyn Conn, session: &str, before: Head, lines: &[Line]) -> database::Result<Head> {
    let mut head = before;
    let mut bytes = 0_usize;
    for chunk in lines.chunks(INSERTED_AT_ONCE) {
        let mut values = Vec::with_capacity(chunk.len() * 6);
        let mut slots = Vec::with_capacity(chunk.len());
        for line in chunk {
            head.last += 1;
            if line.talk {
                head.talk = head.last;
            }
            let text = log::numbered(&line.body, u64::try_from(head.last).unwrap_or(0)).trim_end().to_owned();
            bytes += text.len();
            let at = values.len();
            slots.push(format!("(?{}, ?{}, ?{}, ?{}, ?{}, ?{})", at + 1, at + 2, at + 3, at + 4, at + 5, at + 6));
            values.extend_from_slice(args![session, head.last, line.kind, line.talk, text, line.said]);
        }
        let sql =
            format!("INSERT INTO session_entries (session, seq, kind, talk, line, said) VALUES {}", slots.join(", "));
        conn.execute(&sql, &values)?;
    }
    let now = database::now_ms(conn)?;
    conn.execute(
        "UPDATE session_logs SET last = ?2, talk = ?3, bytes = bytes + ?4, updated = ?5 WHERE session = ?1",
        args![session, head.last, head.talk, bytes, now],
    )?;
    if let Some((owner, application)) = lines.iter().find_map(|line| line.opened.as_ref()) {
        conn.execute(
            "UPDATE session_logs SET owner = ?2, application = ?3 WHERE session = ?1 AND owner IS NULL",
            args![session, owner, application],
        )?;
    }
    Ok(head)
}

pub(crate) fn since_restart(conn: &mut dyn Conn, session: &str) -> database::Result<i64> {
    let sql = "SELECT MAX(seq) FROM session_entries WHERE session = ?1 AND kind = ?2";
    Ok(conn.one::<Option<i64>>(sql, args![session, log::RESTARTED])?.flatten().unwrap_or(0))
}

pub(crate) fn each_spoken(
    conn: &mut dyn Conn,
    session: &str,
    from: i64,
    see: &mut dyn FnMut(&str),
) -> database::Result<()> {
    let mut after = from - 1;
    loop {
        let rows = conn.query(
            "SELECT seq, line FROM session_entries WHERE session = ?1 AND talk = 1 AND seq > ?2 ORDER BY seq LIMIT ?3",
            args![session, after, PAGE],
        )?;
        let Some(last) = rows.last() else { return Ok(()) };
        after = last.get(0)?;
        for row in &rows {
            see(&row.get::<String>(1)?);
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Spoken {
    pub history: Vec<Message>,
    pub skipped: usize,
}

pub(crate) fn spoken(conn: &mut dyn Conn, session: &str) -> database::Result<Spoken> {
    let from = since_restart(conn, session)?;
    let mut spoken = Spoken::default();
    each_spoken(conn, session, from, &mut |line| match log::decoded(line) {
        Ok(entry) => log::follow(&mut spoken.history, entry),
        Err(error) => {
            tracing::warn!(%error, "skipping a conversation line that does not parse");
            spoken.skipped += 1;
        }
    })?;
    Ok(spoken)
}

pub(crate) fn every(conn: &mut dyn Conn, session: &str) -> database::Result<(Vec<Entry>, usize)> {
    let (mut entries, mut skipped, mut after) = (Vec::new(), 0, 0_i64);
    loop {
        let rows = conn.query(
            "SELECT seq, line FROM session_entries WHERE session = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
            args![session, after, PAGE],
        )?;
        let Some(last) = rows.last() else { return Ok((entries, skipped)) };
        after = last.get(0)?;
        for row in &rows {
            match log::decoded(&row.get::<String>(1)?) {
                Ok(entry) => entries.push(entry),
                Err(_) => skipped += 1,
            }
        }
    }
}

pub(crate) fn shown_after(
    conn: &mut dyn Conn,
    session: &str,
    seen: i64,
    see: &mut dyn FnMut(Entry, usize),
) -> database::Result<i64> {
    let traced = "SELECT MIN(seq) FROM session_entries WHERE session = ?1 AND talk = 0";
    let first = conn.one::<Option<i64>>(traced, args![session])?.flatten().unwrap_or(i64::MAX);
    let mut after = seen;
    loop {
        let rows = conn.query(
            "SELECT seq, line FROM session_entries WHERE session = ?1 AND seq > ?2
             AND (kind IN ('event', 'prompted', 'shown') OR (talk = 1 AND seq < ?3)) ORDER BY seq LIMIT ?4",
            args![session, after, first, PAGE],
        )?;
        let Some(last) = rows.last() else { return Ok(after) };
        after = last.get(0)?;
        for row in &rows {
            let line: String = row.get(1)?;
            match log::decoded(&line) {
                Ok(entry) => see(entry, line.len()),
                Err(error) => tracing::warn!(%error, "skipping a line of a conversation that does not parse"),
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Heard {
    said: Vec<(bool, String)>,
    pub prompts: Vec<(u64, String)>,
}

impl Heard {
    pub(crate) fn turns(&self) -> impl Iterator<Item = (bool, &str)> {
        self.said.iter().filter(|(_, text)| !text.trim().is_empty()).map(|(user, text)| (*user, text.as_str()))
    }

    fn follow(&mut self, entry: Entry) {
        match entry {
            Entry::Message(message) => self.said.push((message.role == Role::User, message.text())),
            Entry::Truncated { keep } | Entry::Amended { keep } => self.said.truncate(keep),
            Entry::Restarted => self.said.clear(),
            Entry::Prompted { at_ms, prompt } => self.prompts.push((at_ms, prompt)),
            _ => {}
        }
    }
}

pub(crate) fn heard(conn: &mut dyn Conn, session: &str) -> database::Result<Heard> {
    let mut heard = Heard::default();
    let from = since_restart(conn, session)?;
    each_spoken(conn, session, from, &mut |line| {
        if let Ok(entry) = log::decoded(line) {
            heard.follow(entry);
        }
    })?;
    let mut after = 0_i64;
    loop {
        let rows = conn.query(
            "SELECT seq, line FROM session_entries WHERE session = ?1 AND kind = 'prompted' AND seq > ?2
             ORDER BY seq LIMIT ?3",
            args![session, after, PAGE],
        )?;
        let Some(last) = rows.last() else { return Ok(heard) };
        after = last.get(0)?;
        for row in &rows {
            if let Ok(entry) = log::decoded(&row.get::<String>(1)?) {
                heard.follow(entry);
            }
        }
    }
}
