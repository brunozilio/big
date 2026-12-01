use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use agent_engine::history::{History, Hit, Kept, Named, Place, Query, Read, Reader, Session, Shelf};
use agent_engine::sessions::scoped_id;

use crate::catalog::SessionCatalog;
use crate::data_root::DataRoot;

pub(crate) const CURRENT: &str = "current";

pub trait Readers: Send + Sync {
    fn everyone_reads_everything(&self) -> bool;
    fn principal(&self, owner: &str) -> String;
    fn owner_of(&self, session: &str) -> Option<String>;
}

#[derive(Clone, Default)]
pub(crate) struct ReadBy(Arc<RwLock<Option<Arc<dyn Readers>>>>);

impl ReadBy {
    pub(crate) fn install(&self, readers: Arc<dyn Readers>) {
        if let Ok(mut held) = self.0.write() {
            *held = Some(readers);
        }
    }

    pub(crate) fn scoped(&self) -> Option<Arc<dyn Readers>> {
        let held = self.0.read().ok().and_then(|held| held.clone());
        held.filter(|readers| !readers.everyone_reads_everything())
    }
}

fn known(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty())
}

pub(crate) fn sees(
    readers: &dyn Readers,
    reader: &Reader,
    session: Option<&str>,
    owner: Option<&str>,
    application: Option<&str>,
) -> bool {
    let Some(asking) = known(reader.owner.as_deref()) else { return false };
    let owner = match owner {
        Some(owner) => known(Some(owner)).map(str::to_owned),
        None => session.and_then(|session| readers.owner_of(session)),
    };
    let Some(owner) = owner else { return false };
    known(application) == known(reader.application.as_deref())
        && readers.principal(&owner) == readers.principal(asking)
}

pub struct KeptHistory {
    root: DataRoot,
    catalog: Arc<dyn SessionCatalog>,
    readers: ReadBy,
}

impl KeptHistory {
    pub(crate) fn new(root: DataRoot, catalog: Arc<dyn SessionCatalog>, readers: ReadBy) -> Self {
        Self { root, catalog, readers }
    }

    fn shelf(&self, reader: &Reader) -> Shelf {
        let mut kept = vec![Kept { name: CURRENT.to_owned(), dir: self.root.sessions() }];
        kept.extend(self.root.former().into_iter().map(|(name, _, sessions)| Kept { name, dir: sessions }));
        let shelf = self.catalog.read().listed().iter().fold(Shelf::new(kept), |shelf, listed| {
            let id = scoped_id(&listed.cwd, &listed.session).0;
            let named = Named {
                session: listed.session.0.clone(),
                title: listed.title.clone(),
                cwd: listed.cwd.display().to_string(),
            };
            shelf.named(id, named)
        });
        let Some(readers) = self.readers.scoped() else { return shelf };
        let reader = reader.clone();
        shelf.seen_by(Arc::new(move |session, told| {
            sees(readers.as_ref(), &reader, session, told.owner.as_deref(), told.application.as_deref())
        }))
    }
}

fn own_folder() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(brand::DIR))
}

impl History for KeptHistory {
    fn places(&self, _reader: &Reader) -> Vec<Place> {
        if self.readers.scoped().is_some() {
            return Vec::new();
        }
        let mut places = vec![
            Place::new("data", self.root.data(), "everything this computer keeps for the app"),
            Place::new(
                "sessions",
                self.root.sessions(),
                "one <id>.jsonl per conversation, chats and work-item steps alike: the messages, then trace lines with each prompt, run and tool call",
            ),
            Place::new("logs", self.root.logs(), "the server log, one JSON line per event"),
        ];
        if let Some(database) = self.root.database() {
            places.push(Place::new(
                "database",
                database,
                "SQLite: the session list (titles, folders, dates), memories, applications, work items and their events, connections and preferences",
            ));
        }
        if let Some(memory) = self.root.memory() {
            places.push(Place::new("memory", memory, "memory kept before it moved into the database"));
        }
        if let Some(own) = own_folder() {
            places.push(Place::new("own", own, "the user's settings, skills, agents, tools and content overrides"));
        }
        for (name, data, _) in self.root.former() {
            places.push(Place::new(&format!("former:{name}"), data, "data kept while the app had a former name"));
        }
        places
    }

    fn sessions(&self, reader: &Reader, query: &Query) -> Result<Vec<Session>, String> {
        Ok(self.shelf(reader).sessions(query))
    }

    fn search(&self, reader: &Reader, query: &Query) -> Result<Vec<Hit>, String> {
        Ok(self.shelf(reader).search(query))
    }

    fn read(&self, reader: &Reader, session: &str, from: usize, count: usize) -> Result<Read, String> {
        self.shelf(reader).read(session, from, count)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use domain::SessionId;

    use super::*;
    use crate::catalog::InMemorySessionCatalog;

    #[test]
    fn a_session_found_on_disk_carries_the_title_the_catalog_gave_it() {
        let data = tempfile::tempdir().expect("data");
        let root = DataRoot::under(data.path());
        let catalog: Arc<dyn SessionCatalog> = Arc::new(InMemorySessionCatalog::default());
        let (cwd, id) = (Path::new("/work/gateway"), SessionId("s1".into()));
        catalog.update(&mut |kept| kept.started(&id, cwd, 1));
        catalog.update(&mut |kept| kept.rename(&id, "Gateway em Go"));
        std::fs::create_dir_all(root.sessions()).expect("dir");
        let line = serde_json::json!({"kind": "prompted", "at_ms": 3, "prompt": "uma gateway em Go", "seq": 1});
        std::fs::write(root.sessions().join(format!("{}.jsonl", scoped_id(cwd, &id).0)), format!("{line}\n"))
            .expect("write");
        let history = KeptHistory::new(root, catalog, ReadBy::default());
        let hits = history.search(&Reader::default(), &Query { text: "gateway".into(), limit: 5, ..Query::default() }).expect("searched");
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].session.title.as_deref(), Some("Gateway em Go"));
        assert_eq!(hits[0].session.cwd.as_deref(), Some("/work/gateway"));
        assert_eq!(hits[0].session.kept_in, CURRENT);
        let places = history.places(&Reader::default());
        assert!(places.iter().any(|place| place.name == "sessions" && place.exists));
        assert!(places.iter().all(|place| !place.name.starts_with("former:")), "a folder of its own has no past");
    }

    pub(crate) struct Shared;

    impl Readers for Shared {
        fn everyone_reads_everything(&self) -> bool {
            false
        }
        fn principal(&self, owner: &str) -> String {
            owner.strip_prefix("service:").map_or(owner, |held| held.split(':').next().unwrap_or(held)).to_owned()
        }
        fn owner_of(&self, session: &str) -> Option<String> {
            (session == "recorded").then(|| "ana".to_owned())
        }
    }

    pub(crate) fn by(owner: &str, application: Option<&str>) -> Reader {
        Reader { owner: Some(owner.to_owned()), application: application.map(str::to_owned) }
    }

    pub(crate) fn only_the_owner_and_its_application_are_seen(history: &dyn History, kept: &[(&str, &str, &str)]) {
        let query = Query { text: "segredo".into(), limit: 50, ..Query::default() };
        let seen = |reader: &Reader| {
            let mut found: Vec<String> = history
                .search(reader, &query)
                .expect("searched")
                .into_iter()
                .map(|hit| hit.excerpt.split_whitespace().last().unwrap_or_default().to_owned())
                .collect();
            found.sort();
            found.dedup();
            assert_eq!(history.sessions(reader, &query).expect("listed").len(), found.len());
            found
        };
        assert_eq!(seen(&by("ana", None)), ["ana-chat", "ana-recorded"]);
        assert_eq!(seen(&by("ana", Some("app-1"))), ["ana-app-1"]);
        assert_eq!(seen(&by("service:ana:agent", Some("app-1"))), ["ana-app-1"], "an agent of hers");
        assert_eq!(seen(&by("bia", None)), ["bia-chat"]);
        assert!(seen(&by("bia", Some("app-1"))).is_empty());
        assert!(seen(&Reader::default()).is_empty(), "a run of nobody reads nothing");
        for (session, owner, _) in kept {
            assert_eq!(history.read(&by("bia", None), session, 0, 5).is_ok(), *owner == "bia", "{session}");
        }
        assert!(history.places(&by("ana", None)).is_empty(), "the server's folders are nobody's");
    }

    pub(crate) const KEPT: [(&str, Option<&str>, Option<&str>, &str); 5] = [
        ("s-ana-chat", Some("ana"), None, "segredo ana-chat"),
        ("s-ana-app", Some("service:ana:dev"), Some("app-1"), "segredo ana-app-1"),
        ("s-bia-chat", Some("bia"), None, "segredo bia-chat"),
        ("recorded", None, None, "segredo ana-recorded"),
        ("s-unknown", None, None, "segredo unknown"),
    ];

    #[test]
    fn a_person_never_reads_the_conversations_of_another_nor_of_another_application() {
        use agent_engine::sessions::{Entry, FileSessions, Sessions};
        let data = tempfile::tempdir().expect("data");
        let root = DataRoot::under(data.path());
        let catalog: Arc<dyn SessionCatalog> = Arc::new(InMemorySessionCatalog::default());
        let store = FileSessions::new(root.sessions());
        let cwd = Path::new("/work");
        let mut kept = Vec::new();
        for (session, owner, application, text) in KEPT {
            let id = SessionId(session.to_owned());
            catalog.update(&mut |listed| listed.started(&id, cwd, 1));
            store.record(cwd, &id, &Entry::Prompted { at_ms: 1, prompt: text.to_owned() }).expect("prompted");
            if let Some(owner) = owner {
                let run = domain::trace::RunInfo {
                    owner: Some(owner.to_owned()),
                    application: application.map(str::to_owned),
                    ..Default::default()
                };
                store.record(cwd, &id, &Entry::Opened { at_ms: 2, run }).expect("opened");
            }
            store.flush_trace(cwd, &id);
            kept.push((scoped_id(cwd, &id).0, owner.unwrap_or("ana")));
        }
        let readers = ReadBy::default();
        let history = KeptHistory::new(root, catalog, readers.clone());
        let query = Query { text: "segredo".into(), limit: 50, ..Query::default() };
        assert_eq!(history.search(&Reader::default(), &query).expect("all").len(), 5, "one person alone reads all");
        readers.install(Arc::new(Shared));
        let kept: Vec<(&str, &str, &str)> = kept.iter().map(|(id, owner)| (id.as_str(), *owner, "")).collect();
        only_the_owner_and_its_application_are_seen(&history, &kept);
    }
}
