use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use objects::{Key, Objects, Put};
use platform::sync::Locked;

use super::contents::Contents;

const SPACE: &str = "checkpoints";
const MOST_READ: u64 = 64 << 20;
const PAGE: u32 = 1000;
const SETTLED: Duration = Duration::from_secs(60 * 60);
const REMEMBERED_AT_MOST: usize = 4_096;

type Place = Box<dyn Fn() -> Option<Objects> + Send + Sync>;

pub(crate) struct StoredContents<R> {
    rows: R,
    place: Place,
    settled: Duration,
    swept: Mutex<HashMap<String, Instant>>,
    kept: Mutex<HashMap<Key, Instant>>,
}

impl<R: Contents> StoredContents<R> {
    pub(crate) fn over(rows: R) -> Self {
        Self::at(rows, Box::new(objects::installed), SETTLED)
    }

    fn at(rows: R, place: Place, settled: Duration) -> Self {
        Self { rows, place, settled, swept: Mutex::default(), kept: Mutex::default() }
    }

    fn objects(&self) -> Option<Objects> {
        (self.place)().filter(Objects::shared)
    }

    fn recent(&self, key: &Key) -> bool {
        self.kept.locked().get(key).is_some_and(|at| at.elapsed() < self.settled / 2)
    }

    fn remember(&self, key: Key) {
        let mut kept = self.kept.locked();
        if kept.len() >= REMEMBERED_AT_MOST {
            kept.clear();
        }
        kept.insert(key, Instant::now());
    }

    fn due(&self, session: &str) -> bool {
        let mut swept = self.swept.locked();
        if swept.get(session).is_some_and(|at| at.elapsed() < self.settled) {
            return false;
        }
        if swept.len() >= REMEMBERED_AT_MOST {
            swept.clear();
        }
        swept.insert(session.to_owned(), Instant::now());
        true
    }

    fn sweep(&self, objects: &Objects, session: &str, digests: &[String]) -> objects::Result<()> {
        let before = SystemTime::now().checked_sub(self.settled).and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        let before = before.map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0));
        let mut cursor: Option<String> = None;
        loop {
            let page = objects.now().list(&format!("{SPACE}/{session}/"), cursor.as_deref(), PAGE)?;
            for listed in page.objects {
                let key = Key::new(listed.key)?;
                let unused = !digests.iter().any(|digest| digest == key.name());
                if unused && listed.modified > 0 && listed.modified < before {
                    objects.now().delete(&key)?;
                }
            }
            match page.cursor {
                Some(next) => cursor = Some(next),
                None => return Ok(()),
            }
        }
    }
}

fn key(session: &str, digest: &str) -> Option<Key> {
    Key::of(SPACE, &[session, digest]).ok()
}

impl<R: Contents> Contents for StoredContents<R> {
    fn has(&self, session: &str, digest: &str) -> Result<bool, String> {
        let recent = self.objects().is_some() && key(session, digest).is_some_and(|key| self.recent(&key));
        Ok(recent || self.rows.has(session, digest)?)
    }

    fn keep(&self, session: &str, digest: &str, bytes: &[u8]) -> Result<(), String> {
        if let (Some(objects), Some(key)) = (self.objects(), key(session, digest)) {
            match objects.now().put(&key, bytes.to_vec(), Put::of("application/octet-stream")) {
                Ok(_) => {
                    self.remember(key);
                    return Ok(());
                }
                Err(error) => tracing::warn!(%error, "a checkpoint's file goes to the database instead"),
            }
        }
        self.rows.keep(session, digest, bytes)
    }

    fn read(&self, session: &str, digest: &str) -> Result<Vec<u8>, String> {
        let mut unread = None;
        if let (Some(objects), Some(key)) = (self.objects(), key(session, digest)) {
            match objects.now().read(&key, MOST_READ) {
                Ok(Some(bytes)) if agent_engine::checkpoints::digest_of(&bytes) == digest => return Ok(bytes),
                Ok(Some(_)) => unread = Some("a file kept by a checkpoint is not what was kept".to_owned()),
                Ok(None) => {}
                Err(error) => unread = Some(format!("a file kept by a checkpoint could not be read: {error}")),
            }
        }
        self.rows.read(session, digest).map_err(|error| unread.unwrap_or(error))
    }

    fn keep_only(&self, session: &str, digests: &[String]) -> Result<(), String> {
        self.rows.keep_only(session, digests)?;
        if let Some(objects) = self.objects()
            && key(session, "x").is_some()
            && self.due(session)
            && let Err(error) = self.sweep(&objects, session, digests)
        {
            tracing::warn!(%error, "files of past checkpoints stay in the storage");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use agent_engine::checkpoints::digest_of;

    use super::*;

    #[derive(Default)]
    struct Rows(Mutex<BTreeMap<String, Vec<u8>>>);

    impl Contents for Rows {
        fn has(&self, _: &str, digest: &str) -> Result<bool, String> {
            Ok(self.0.locked().contains_key(digest))
        }

        fn keep(&self, _: &str, digest: &str, bytes: &[u8]) -> Result<(), String> {
            self.0.locked().insert(digest.to_owned(), bytes.to_vec());
            Ok(())
        }

        fn read(&self, _: &str, digest: &str) -> Result<Vec<u8>, String> {
            self.0.locked().get(digest).cloned().ok_or_else(|| "gone".to_owned())
        }

        fn keep_only(&self, _: &str, digests: &[String]) -> Result<(), String> {
            self.0.locked().retain(|digest, _| digests.contains(digest));
            Ok(())
        }
    }

    fn server(dir: &tempfile::TempDir, place: &objects::testing::Place, settled: Duration) -> StoredContents<Rows> {
        let objects = Objects::remote(dir.path(), place.remote(""));
        StoredContents::at(Rows::default(), Box::new(move || Some(objects.clone())), settled)
    }

    #[test]
    fn what_one_server_kept_the_other_reads_and_what_only_the_rows_have_is_still_read() {
        let place = objects::testing::Place::start();
        let dirs = [tempfile::tempdir().expect("one"), tempfile::tempdir().expect("two")];
        let (one, two) = (server(&dirs[0], &place, SETTLED), server(&dirs[1], &place, SETTLED));
        let digest = digest_of(b"before");
        assert_eq!(one.has("s", &digest), Ok(false));
        one.keep("s", &digest, b"before").expect("kept");
        assert_eq!((one.has("s", &digest), two.has("s", &digest)), (Ok(true), Ok(false)), "not sent again so soon");
        one.keep("s", &digest, b"before").expect("and again");
        assert!(one.rows.0.locked().is_empty(), "the bytes are not in the database");
        assert_eq!(two.read("s", &digest).as_deref(), Ok(b"before".as_slice()));
        assert!(two.read("another", &digest).is_err(), "each conversation has its own");
        let older = digest_of(b"older");
        two.rows.keep("s", &older, b"older").expect("from before the storage");
        assert_eq!(two.read("s", &older).as_deref(), Ok(b"older".as_slice()));
    }

    #[test]
    fn a_storage_that_fails_keeps_in_the_rows_and_a_changed_file_is_never_given() {
        let place = objects::testing::Place::start();
        let dir = tempfile::tempdir().expect("dir");
        let one = server(&dir, &place, SETTLED);
        let digest = digest_of(b"before");
        place.refuse(&[500; 4]);
        one.keep("s", &digest, b"before").expect("kept");
        assert_eq!(one.read("s", &digest).as_deref(), Ok(b"before".as_slice()));
        let other = digest_of(b"other");
        one.keep("s", &other, b"other").expect("kept");
        place.corrupt();
        assert!(one.read("s", &other).is_err());
    }

    #[test]
    fn files_no_checkpoint_has_go_only_after_they_settled() {
        let place = objects::testing::Place::start();
        let dir = tempfile::tempdir().expect("dir");
        let (kept, gone) = (digest_of(b"kept"), digest_of(b"gone"));
        let recent = server(&dir, &place, SETTLED);
        for (digest, bytes) in [(&kept, b"kept"), (&gone, b"gone")] {
            recent.keep("s", digest, bytes).expect("kept");
            recent.keep("other", digest, bytes).expect("kept");
        }
        place.date_everything("Thu, 01 Jan 2099 00:00:00 GMT");
        recent.keep_only("s", std::slice::from_ref(&kept)).expect("kept only");
        assert_eq!(place.keys().len(), 4, "too recent");
        place.date_everything("Thu, 01 Jan 2026 00:00:00 GMT");
        recent.keep_only("s", std::slice::from_ref(&kept)).expect("kept only");
        assert_eq!(place.keys().len(), 4, "not looked at again so soon");
        server(&dir, &place, SETTLED).keep_only("s", std::slice::from_ref(&kept)).expect("kept only");
        assert_eq!(place.keys().len(), 3);
        assert!(!place.keys().contains(&format!("checkpoints/s/{gone}")));
    }
}
