use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use agent_engine::tools::kept::{AgentFolder, AgentFolders};
use database::args;
use platform::sync::Locked;

use super::big_files::{BigFiles, Limits, folder_of};
use super::{Shared, revision};
use crate::db::Db;

const SAVED_EVERY: Duration = Duration::from_secs(5);
const LEFT_BEHIND: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const FILES_AT_MOST: usize = 500;
const TRIES: usize = 8;

pub(crate) struct DbFolders {
    db: Db,
    root: PathBuf,
    big: Arc<BigFiles>,
}

impl DbFolders {
    pub(crate) fn on(shared: &Shared) -> Self {
        Self::with(shared, BigFiles::installed())
    }

    pub(crate) fn with(shared: &Shared, big: BigFiles) -> Self {
        let root = std::env::temp_dir().join(format!("{}-agent-memory", brand::COMMAND));
        forget_old(&root);
        Self { db: shared.db.clone(), root, big: Arc::new(big) }
    }
}

fn forget_old(root: &Path) {
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let touched = entry.metadata().and_then(|meta| meta.modified()).ok().and_then(|at| at.elapsed().ok());
        if touched.is_some_and(|since| since > LEFT_BEHIND) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

impl AgentFolders for DbFolders {
    fn open(&self, owner: &str, agent: &str) -> Result<Arc<dyn AgentFolder>, String> {
        let dir = self.root.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        platform::make_private_dir(&dir).map_err(|error| error.to_string())?;
        let dir = dir.canonicalize().map_err(|error| error.to_string())?;
        let folder = Arc::new(Folder {
            db: self.db.clone(),
            owner: owner.to_owned(),
            agent: agent.to_owned(),
            big: Arc::clone(&self.big),
            place: folder_of(owner, agent),
            dir,
            known: Mutex::default(),
            left: Mutex::default(),
        });
        folder.filled()?;
        saved_now_and_then(Arc::downgrade(&folder));
        Ok(folder)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Known {
    revision: String,
    body: Vec<u8>,
    stored: bool,
}

struct Row {
    revision: String,
    body: Vec<u8>,
    mark: String,
}

impl Row {
    fn of(row: &database::Row, from: usize) -> database::Result<Row> {
        Ok(Row { body: row.get(from)?, revision: row.get(from + 1)?, mark: row.get(from + 2)? })
    }

    fn stored(&self) -> bool {
        self.mark.strip_prefix(self.revision.as_str()).is_some_and(|rest| rest.starts_with(':'))
    }
}

struct Next<'a> {
    revision: String,
    body: &'a [u8],
    mark: Option<String>,
}

const ROW: &str = "SELECT body, revision, stored FROM agent_files WHERE owner = ?1 AND agent = ?2 AND path = ?3";

struct Folder {
    db: Db,
    owner: String,
    agent: String,
    big: Arc<BigFiles>,
    place: String,
    dir: PathBuf,
    known: Mutex<BTreeMap<String, Known>>,
    left: Mutex<BTreeSet<String>>,
}

fn saved_now_and_then(folder: Weak<Folder>) {
    platform::named::spawn("agent-memory", move || {
        loop {
            std::thread::sleep(SAVED_EVERY);
            let Some(folder) = folder.upgrade() else { return };
            folder.saved();
        }
    });
}

fn plain(path: &str) -> bool {
    let path = Path::new(path);
    path.components().next().is_some() && path.components().all(|part| matches!(part, Component::Normal(_)))
}

fn merged(base: &[u8], theirs: &[u8], ours: &[u8]) -> Vec<u8> {
    let (Ok(base), Ok(theirs), Ok(ours)) =
        (std::str::from_utf8(base), std::str::from_utf8(theirs), std::str::from_utf8(ours))
    else {
        return ours.to_vec();
    };
    let known: BTreeSet<&str> = base.lines().chain(theirs.lines()).collect();
    let mut text = theirs.to_owned();
    for line in ours.lines().filter(|line| !known.contains(line)) {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(line);
        text.push('\n');
    }
    text.into_bytes()
}

fn paths_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let listed = std::fs::read_dir(&folder).inspect_err(|error| {
            tracing::warn!(%error, path = %folder.display(), "a folder of an agent's memory could not be read");
        });
        for entry in listed.into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
            } else if let Some(name) = path.strip_prefix(dir).ok().and_then(Path::to_str) {
                found.push((name.to_owned(), path.clone()));
            }
        }
    }
    found.sort();
    found
}

fn sized(path: &Path, limits: Limits, room: &mut u64) -> bool {
    let Some(length) = std::fs::symlink_metadata(path).ok().filter(std::fs::Metadata::is_file).map(|meta| meta.len())
    else {
        return false;
    };
    if length <= limits.inline {
        return true;
    }
    let fits = length <= limits.file && length <= *room;
    *room -= if fits { length } else { 0 };
    fits
}

pub(crate) struct Found {
    pub files: BTreeMap<String, Vec<u8>>,
    pub left: BTreeSet<String>,
}

pub(crate) fn files_in(dir: &Path, limits: Limits, first: impl Fn(&str) -> bool) -> Found {
    let mut room = limits.folder;
    let (known, new): (Vec<_>, Vec<_>) = paths_in(dir).into_iter().partition(|(name, _)| first(name));
    let mut found = Found { files: BTreeMap::new(), left: BTreeSet::new() };
    for (name, path) in known.into_iter().chain(new) {
        let fits = found.files.len() < FILES_AT_MOST && sized(&path, limits, &mut room);
        match fits.then(|| std::fs::read(&path)) {
            Some(Ok(body)) => drop(found.files.insert(name, body)),
            Some(Err(_)) | None => drop(found.left.insert(name)),
        }
    }
    found
}

fn absent(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.is_dir(),
        Err(error) => matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory),
    }
}

impl Folder {
    fn filled(&self) -> Result<(), String> {
        let rows = self.db.read(|conn| {
            let sql = "SELECT path, body, revision, stored FROM agent_files WHERE owner = ?1 AND agent = ?2 ORDER BY path";
            conn.query(sql, args![self.owner, self.agent])?
                .iter()
                .map(|row| Ok((row.get::<String>(0)?, Row::of(row, 1)?)))
                .collect::<database::Result<Vec<(String, Row)>>>()
        });
        let rows = rows.map_err(|error| error.to_string())?;
        let stored: Vec<String> =
            rows.iter().filter(|(_, row)| row.stored()).map(|(_, row)| row.revision.clone()).collect();
        let mut known = self.known.locked();
        for (path, row) in rows.into_iter().filter(|(path, _)| plain(path)) {
            match self.brought(&path, row) {
                Ok(Some(kept)) => {
                    self.written(&path, &kept.body)?;
                    known.insert(path, kept);
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(agent = self.agent, path, error, "a big file of an agent's memory was not brought here");
                }
            }
        }
        if !stored.is_empty() {
            self.big.swept(&self.place, &stored);
        }
        Ok(())
    }

    fn brought(&self, path: &str, row: Row) -> Result<Option<Known>, String> {
        let mut row = row;
        for _ in 0..TRIES {
            if !row.stored() {
                return Ok(Some(Known { revision: row.revision, body: row.body, stored: false }));
            }
            if let Some(body) = self.big.read(&self.place, &row.revision, &row.mark)? {
                return Ok(Some(Known { revision: row.revision, body, stored: true }));
            }
            let again = self.db.read(|conn| {
                conn.row(ROW, args![self.owner, self.agent, path])?.map(|found| Row::of(&found, 0)).transpose()
            });
            match again.map_err(|error| error.to_string())? {
                Some(found) if found.revision != row.revision => row = found,
                Some(_) => return Err("the storage no longer has it".to_owned()),
                None => return Ok(None),
            }
        }
        Err("the file kept changing while it was being read".to_owned())
    }

    fn written(&self, path: &str, body: &[u8]) -> Result<(), String> {
        let file = self.dir.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        platform::private_file::replace(&file, body).map_err(|error| error.to_string())
    }

    fn told(&self, left: &BTreeSet<String>) {
        let mut before = self.left.locked();
        for path in left.difference(&before) {
            tracing::warn!(
                agent = self.agent,
                path,
                "a file of an agent's memory is too big, too many or unreadable; what was kept of it stays as it was"
            );
        }
        before.clone_from(left);
    }

    fn saved(&self) {
        if !self.dir.is_dir() {
            return;
        }
        let mut known = self.known.locked();
        let Found { files, left } = files_in(&self.dir, self.big.limits(), |path| known.contains_key(path));
        self.told(&left);
        let gone: Vec<String> = known.keys().filter(|path| absent(&self.dir.join(path))).cloned().collect();
        if !self.dir.is_dir() {
            return;
        }
        for path in gone {
            if self.forgotten(&path, known.get(&path)) {
                known.remove(&path);
            }
        }
        for (path, body) in files {
            if known.get(&path).is_some_and(|kept| kept.body == body) {
                continue;
            }
            match self.kept(&path, known.get(&path), &body) {
                Ok(kept) => {
                    if kept.body != body
                        && let Err(error) = self.written(&path, &kept.body)
                    {
                        tracing::warn!(%error, "what another run wrote in an agent's memory was not brought here");
                    }
                    known.insert(path, kept);
                }
                Err(error) => tracing::warn!(%error, "a file of an agent's memory was not kept"),
            }
        }
    }

    fn forgotten(&self, path: &str, kept: Option<&Known>) -> bool {
        let Some(kept) = kept else { return true };
        let gone = self.db.transact(|conn| {
            conn.execute(
                "DELETE FROM agent_files WHERE owner = ?1 AND agent = ?2 AND path = ?3 AND revision = ?4",
                args![self.owner, self.agent, path, kept.revision],
            )
        });
        match gone {
            Ok(0) => true,
            Ok(_) => {
                self.let_go(Some(kept));
                true
            }
            Err(error) => {
                tracing::warn!(%error, "a file of an agent's memory was not forgotten");
                false
            }
        }
    }

    fn let_go(&self, past: Option<&Known>) {
        if let Some(past) = past.filter(|past| past.stored) {
            self.big.forgotten(&self.place, &past.revision);
        }
    }

    fn kept(&self, path: &str, before: Option<&Known>, body: &[u8]) -> Result<Known, String> {
        let mut base = before.cloned();
        let mut wanted = body.to_vec();
        for _ in 0..TRIES {
            let revision = revision();
            let mark = self.big.kept(&self.place, &revision, &wanted)?;
            let next = Next { revision, body: &wanted, mark };
            let swapped = self.swapped(path, base.as_ref(), &next);
            let stored = next.mark.is_some();
            if stored && !matches!(swapped, Ok((true, _))) {
                self.big.forgotten(&self.place, &next.revision);
            }
            let (expected, found) = swapped?;
            if expected {
                let revision = next.revision;
                self.let_go(base.as_ref());
                return Ok(Known { revision, body: wanted, stored });
            }
            let theirs = match found {
                Some(row) => self.brought(path, row)?,
                None => None,
            };
            let was = base.as_ref().map(|kept| kept.body.clone()).unwrap_or_default();
            wanted = merged(&was, theirs.as_ref().map(|kept| kept.body.as_slice()).unwrap_or_default(), &wanted);
            base = theirs;
        }
        Err("the file kept changing while it was being saved".to_owned())
    }

    fn swapped(&self, path: &str, base: Option<&Known>, next: &Next<'_>) -> Result<(bool, Option<Row>), String> {
        let (body, mark): (&[u8], &str) = match &next.mark {
            Some(mark) => (&[], mark),
            None => (next.body, ""),
        };
        let swapped = self.db.transact(|conn| {
            let changed = match base {
                Some(base) => conn.execute(
                    "UPDATE agent_files SET body = ?4, revision = ?5, stored = ?7
                     WHERE owner = ?1 AND agent = ?2 AND path = ?3 AND revision = ?6",
                    args![self.owner, self.agent, path, body, next.revision, base.revision, mark],
                )?,
                None => conn.execute(
                    "INSERT INTO agent_files (owner, agent, path, body, revision, stored) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (owner, agent, path) DO NOTHING",
                    args![self.owner, self.agent, path, body, next.revision, mark],
                )?,
            };
            if changed > 0 {
                return Ok((true, None));
            }
            let row = conn.row(ROW, args![self.owner, self.agent, path])?;
            Ok((false, row.map(|row| Row::of(&row, 0)).transpose()?))
        });
        swapped.map_err(|error| error.to_string())
    }
}

impl AgentFolder for Folder {
    fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        self.saved();
        if let Err(error) = std::fs::remove_dir_all(&self.dir) {
            tracing::debug!(%error, "the local copy of an agent's memory was left behind");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::{Place, on_postgres};

    fn folders(place: &Place) -> DbFolders {
        DbFolders::on(&Shared::on(place.open(), Path::new("/srv")))
    }

    fn read(folder: &Arc<dyn AgentFolder>, name: &str) -> String {
        std::fs::read_to_string(folder.dir().join(name)).unwrap_or_default()
    }

    fn what_an_agent_learns_is_read_on_another_server_by_the_same_person(place: &Place) {
        let (one, two) = (folders(place), folders(place));
        let first = one.open("ana", "reviewer").expect("opened");
        std::fs::write(first.dir().join("MEMORY.md"), "fact one\n").expect("write");
        std::fs::create_dir(first.dir().join("more")).expect("dir");
        std::fs::write(first.dir().join("more/x.bin"), [0, 159, 146]).expect("write");
        let gone = first.dir().to_path_buf();
        drop(first);
        assert!(!gone.exists(), "the local copy goes with the run");
        let again = two.open("ana", "reviewer").expect("opened");
        assert_eq!(read(&again, "MEMORY.md"), "fact one\n");
        assert_eq!(std::fs::read(again.dir().join("more/x.bin")).expect("bin"), [0, 159, 146]);
        assert_eq!(read(&two.open("bia", "reviewer").expect("opened"), "MEMORY.md"), "", "another person");
        assert_eq!(read(&two.open("ana", "planner").expect("opened"), "MEMORY.md"), "", "another agent");
        std::fs::remove_file(again.dir().join("more/x.bin")).expect("removed");
        drop(again);
        assert!(!one.open("ana", "reviewer").expect("opened").dir().join("more/x.bin").exists());
    }

    fn two_runs_at_once_keep_what_both_learned(place: &Place) {
        let (one, two) = (folders(place), folders(place));
        let seed = one.open("ana", "reviewer").expect("opened");
        std::fs::write(seed.dir().join("MEMORY.md"), "base\n").expect("write");
        drop(seed);
        let (a, b) = (one.open("ana", "reviewer").expect("a"), two.open("ana", "reviewer").expect("b"));
        std::fs::write(a.dir().join("MEMORY.md"), "base\nfrom a\n").expect("write");
        std::fs::write(b.dir().join("MEMORY.md"), "base\nfrom b\n").expect("write");
        drop(a);
        drop(b);
        assert_eq!(read(&one.open("ana", "reviewer").expect("c"), "MEMORY.md"), "base\nfrom a\nfrom b\n");
    }

    #[cfg(unix)]
    fn a_file_that_is_there_but_could_not_be_kept_stays_as_it_was_kept(place: &Place) {
        use std::os::unix::fs::PermissionsExt;
        let folders = folders(place);
        let folder = folders.open("ana", "reviewer").expect("opened");
        let dir = folder.dir().to_path_buf();
        std::fs::create_dir(dir.join("shut")).expect("dir");
        for name in ["big.md", "unreadable.md", "shut/inside.md", "gone.md"] {
            std::fs::write(dir.join(name), format!("first of {name}")).expect("write");
        }
        drop(folder);

        let folder = folders.open("ana", "reviewer").expect("opened");
        let dir = folder.dir().to_path_buf();
        std::fs::write(dir.join("big.md"), "x".repeat(usize::try_from(Limits::INLINE.file).expect("size") + 1)).expect("write");
        std::fs::remove_file(dir.join("gone.md")).expect("removed");
        for (name, mode) in [("unreadable.md", 0o000), ("shut", 0o000)] {
            std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(mode)).expect("mode");
        }
        for at in 0..FILES_AT_MOST {
            std::fs::write(dir.join(format!("a{at}.md")), "new").expect("write");
        }
        drop(folder);

        let again = folders.open("ana", "reviewer").expect("opened");
        for name in ["big.md", "unreadable.md", "shut/inside.md"] {
            assert_eq!(read(&again, name), format!("first of {name}"));
        }
        assert!(!again.dir().join("gone.md").exists(), "a file that is gone is forgotten");
        let _ = std::fs::set_permissions(dir.join("shut"), std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn a_big_file_goes_to_the_storage_and_comes_back_on_another_server(place: &Place) {
        let storage = objects::testing::Place::start();
        let dirs = [tempfile::tempdir().expect("one"), tempfile::tempdir().expect("two")];
        let limits = Limits { inline: 1024, file: 64 * 1024, folder: 100 * 1024 };
        let server = |at: usize, limits: Limits| {
            let objects = objects::Objects::remote(dirs[at].path(), storage.remote(""));
            DbFolders::with(&Shared::on(place.open(), Path::new("/srv")), BigFiles::at(objects, limits))
        };
        let kept_bytes = || {
            let sql = "SELECT COALESCE(MAX(LENGTH(body)), 0) FROM agent_files";
            place.open().read(|conn| conn.one::<i64>(sql, &[])).ok().flatten()
        };
        let (one, two) = (server(0, limits), server(1, limits));
        let line = |text: &str| format!("{text}\n{}\n", "x".repeat(4096));
        let first = one.open("ana", "reviewer").expect("opened");
        std::fs::write(first.dir().join("big.md"), line("base")).expect("write");
        std::fs::write(first.dir().join("huge.md"), "h".repeat(65 * 1024)).expect("write");
        drop(first);
        assert_eq!((kept_bytes(), storage.keys().len()), (Some(0), 1), "only over the limit of one file is left");

        let (a, b) = (one.open("ana", "reviewer").expect("a"), two.open("ana", "reviewer").expect("b"));
        assert_eq!(read(&b, "big.md"), line("base"));
        assert!(read(&two.open("bia", "reviewer").expect("another"), "big.md").is_empty());
        std::fs::write(a.dir().join("big.md"), line("base") + "from a\n").expect("write");
        std::fs::write(b.dir().join("big.md"), line("base") + "from b\n").expect("write");
        drop(a);
        drop(b);
        let again = one.open("ana", "reviewer").expect("again");
        assert_eq!(read(&again, "big.md"), line("base") + "from a\nfrom b\n");
        assert_eq!(storage.keys().len(), 1, "past versions go");
        for at in 0..3 {
            std::fs::write(again.dir().join(format!("more{at}.md")), "m".repeat(40 * 1024)).expect("write");
        }
        drop(again);
        assert_eq!(storage.keys().len(), 3, "a folder has its limit too");

        let small = one.open("ana", "reviewer").expect("small");
        std::fs::write(small.dir().join("big.md"), "short\n").expect("write");
        for at in 0..3 {
            let _ = std::fs::remove_file(small.dir().join(format!("more{at}.md")));
        }
        drop(small);
        assert_eq!((storage.keys().len(), kept_bytes()), (0, Some(6)), "back in the rows, and nothing is left behind");
    }

    #[test]
    fn a_big_file_that_the_storage_refuses_or_changed_is_not_lost() {
        let place = Place::file();
        let storage = objects::testing::Place::start();
        let dir = tempfile::tempdir().expect("dir");
        let limits = Limits { inline: 16, file: 64 * 1024, folder: 64 * 1024 };
        let objects = objects::Objects::remote(dir.path(), storage.remote(""));
        let folders = DbFolders::with(&Shared::on(place.open(), Path::new("/srv")), BigFiles::at(objects.clone(), limits));
        let first = folders.open("ana", "reviewer").expect("opened");
        std::fs::write(first.dir().join("big.md"), "what was learned first\n").expect("write");
        drop(first);
        let second = folders.open("ana", "reviewer").expect("opened");
        std::fs::write(second.dir().join("big.md"), "what was learned after\n").expect("write");
        storage.refuse(&[500; 8]);
        drop(second);
        storage.refuse(&[]);
        assert_eq!(read(&folders.open("ana", "reviewer").expect("opened"), "big.md"), "what was learned first\n");

        let older = "UPDATE agent_files SET body = ?1, revision = 'older'";
        place.open().write(|conn| conn.execute(older, args![b"by an older server\n".as_slice()])).expect("older");
        assert_eq!(read(&folders.open("ana", "reviewer").expect("opened"), "big.md"), "by an older server\n");

        let third = folders.open("ana", "reviewer").expect("opened");
        std::fs::write(third.dir().join("big.md"), "what was learned last of all\n").expect("write");
        drop(third);
        let place_of = folder_of("ana", "reviewer");
        let key = objects::Key::of(super::super::big_files::SPACE, &[&place_of, "orphan"]).expect("key");
        objects.now().put(&key, b"x".to_vec(), objects::Put::of("text/plain")).expect("orphan");
        storage.date_everything("Thu, 01 Jan 2026 00:00:00 GMT");
        drop(folders.open("ana", "reviewer").expect("opened"));
        assert!(!storage.keys().iter().any(|kept| kept.ends_with("orphan")), "{:?}", storage.keys());
        storage.corrupt();
        let last = folders.open("ana", "reviewer").expect("opened");
        assert_eq!(read(&last, "big.md"), "", "a changed file is never given");
    }

    #[test]
    fn stored() {
        a_big_file_goes_to_the_storage_and_comes_back_on_another_server(&Place::file());
    }

    #[cfg(unix)]
    #[test]
    fn not_kept_is_not_gone() {
        a_file_that_is_there_but_could_not_be_kept_stays_as_it_was_kept(&Place::file());
    }

    #[test]
    fn learned() {
        what_an_agent_learns_is_read_on_another_server_by_the_same_person(&Place::file());
    }

    #[test]
    fn both_learned() {
        two_runs_at_once_keep_what_both_learned(&Place::file());
    }

    #[test]
    fn only_plain_paths_are_written() {
        assert!(plain("MEMORY.md") && plain("a/b.md"));
        assert!(!plain("../x") && !plain("/etc/x") && !plain("") && !plain("a/../b"));
    }

    #[cfg(unix)]
    on_postgres!(not_kept_is_not_gone_on_postgres => a_file_that_is_there_but_could_not_be_kept_stays_as_it_was_kept);

    on_postgres!(
        learned_on_postgres => what_an_agent_learns_is_read_on_another_server_by_the_same_person,
        stored_on_postgres => a_big_file_goes_to_the_storage_and_comes_back_on_another_server,
        both_learned_on_postgres => two_runs_at_once_keep_what_both_learned,
    );
}
