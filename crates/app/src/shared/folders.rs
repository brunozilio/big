use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use agent_engine::tools::kept::{AgentFolder, AgentFolders};
use database::args;
use platform::sync::Locked;

use super::{Shared, revision};
use crate::db::Db;

const SAVED_EVERY: Duration = Duration::from_secs(5);
const LEFT_BEHIND: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const FILES_AT_MOST: usize = 500;
const FILE_AT_MOST: u64 = 1024 * 1024;
const TRIES: usize = 8;

pub(crate) struct DbFolders {
    db: Db,
    root: PathBuf,
}

impl DbFolders {
    pub(crate) fn on(shared: &Shared) -> Self {
        let root = std::env::temp_dir().join(format!("{}-agent-memory", brand::COMMAND));
        forget_old(&root);
        Self { db: shared.db.clone(), root }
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
}

struct Folder {
    db: Db,
    owner: String,
    agent: String,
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

fn small(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() <= FILE_AT_MOST)
}

pub(crate) struct Found {
    pub files: BTreeMap<String, Vec<u8>>,
    pub left: BTreeSet<String>,
}

pub(crate) fn files_in(dir: &Path, first: impl Fn(&str) -> bool) -> Found {
    let (known, new): (Vec<_>, Vec<_>) = paths_in(dir).into_iter().partition(|(name, _)| first(name));
    let mut found = Found { files: BTreeMap::new(), left: BTreeSet::new() };
    for (name, path) in known.into_iter().chain(new) {
        let fits = found.files.len() < FILES_AT_MOST && small(&path);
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
            let sql = "SELECT path, body, revision FROM agent_files WHERE owner = ?1 AND agent = ?2 ORDER BY path";
            conn.query(sql, args![self.owner, self.agent])?
                .iter()
                .map(|row| Ok((row.get::<String>(0)?, Known { body: row.get(1)?, revision: row.get(2)? })))
                .collect::<database::Result<Vec<(String, Known)>>>()
        });
        let mut known = self.known.locked();
        for (path, kept) in rows.map_err(|error| error.to_string())? {
            if plain(&path) {
                self.written(&path, &kept.body)?;
                known.insert(path, kept);
            }
        }
        Ok(())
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
        let Found { files, left } = files_in(&self.dir, |path| known.contains_key(path));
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
        gone.inspect_err(|error| tracing::warn!(%error, "a file of an agent's memory was not forgotten")).is_ok()
    }

    fn kept(&self, path: &str, before: Option<&Known>, body: &[u8]) -> Result<Known, String> {
        let mut base = before.cloned();
        let mut wanted = body.to_vec();
        for _ in 0..TRIES {
            let next = revision();
            let (expected, found) = self.swapped(path, base.as_ref(), &wanted, &next)?;
            if expected {
                return Ok(Known { revision: next, body: wanted });
            }
            let theirs = found.unwrap_or_else(|| Known { revision: String::new(), body: Vec::new() });
            let was = base.as_ref().map(|kept| kept.body.clone()).unwrap_or_default();
            wanted = merged(&was, &theirs.body, &wanted);
            base = (!theirs.revision.is_empty()).then_some(theirs);
        }
        Err("the file kept changing while it was being saved".to_owned())
    }

    fn swapped(
        &self,
        path: &str,
        base: Option<&Known>,
        body: &[u8],
        next: &str,
    ) -> Result<(bool, Option<Known>), String> {
        let swapped = self.db.transact(|conn| {
            let changed = match base {
                Some(base) => conn.execute(
                    "UPDATE agent_files SET body = ?4, revision = ?5
                     WHERE owner = ?1 AND agent = ?2 AND path = ?3 AND revision = ?6",
                    args![self.owner, self.agent, path, body, next, base.revision],
                )?,
                None => conn.execute(
                    "INSERT INTO agent_files (owner, agent, path, body, revision) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (owner, agent, path) DO NOTHING",
                    args![self.owner, self.agent, path, body, next],
                )?,
            };
            if changed > 0 {
                return Ok((true, None));
            }
            let sql = "SELECT body, revision FROM agent_files WHERE owner = ?1 AND agent = ?2 AND path = ?3";
            let row = conn.row(sql, args![self.owner, self.agent, path])?;
            Ok((false, row.map(|row| Ok::<Known, database::Error>(Known { body: row.get(0)?, revision: row.get(1)? })).transpose()?))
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
        std::fs::write(dir.join("big.md"), "x".repeat(usize::try_from(FILE_AT_MOST).expect("size") + 1)).expect("write");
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
        both_learned_on_postgres => two_runs_at_once_keep_what_both_learned,
    );
}
