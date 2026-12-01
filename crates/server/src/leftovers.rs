use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use objects::{Key, Listed, Objects};

const PAGE: u32 = 1000;

pub trait Conversations: Send + Sync + std::fmt::Debug {
    fn gone(&self, session: &str) -> Result<bool, String>;
}

static CONVERSATIONS: RwLock<Option<Arc<dyn Conversations>>> = RwLock::new(None);

pub fn install(conversations: Arc<dyn Conversations>) {
    if let Ok(mut kept) = CONVERSATIONS.write() {
        *kept = Some(conversations);
    }
}

fn installed() -> Option<Arc<dyn Conversations>> {
    CONVERSATIONS.read().ok().and_then(|kept| kept.clone())
}

fn browser(group: &str) -> String {
    format!("{}/{group}/", brand::browser::FILES_FOLDER.get())
}

fn of_conversations() -> [String; 2] {
    [format!("{}/", app::SAVED_RESULTS), browser(browser::CONVERSATION_FILES)]
}

fn removed(objects: &Objects, listed: &Listed) -> bool {
    let Ok(key) = Key::new(listed.key.as_str()) else { return false };
    objects.now().delete(&key).unwrap_or_else(|error| {
        tracing::warn!(%error, "a file whose conversation is gone could not be removed");
        false
    })
}

fn swept(objects: &Objects, prefix: &str, wanted: &mut dyn FnMut(&Listed) -> bool) -> usize {
    let (mut cursor, mut count): (Option<String>, usize) = (None, 0);
    loop {
        let page = match objects.now().list(prefix, cursor.as_deref(), PAGE) {
            Ok(page) => page,
            Err(error) => {
                tracing::warn!(%error, "the kept files could not be listed");
                return count;
            }
        };
        for listed in &page.objects {
            if wanted(listed) && removed(objects, listed) {
                count += 1;
            }
        }
        match page.cursor {
            Some(next) => cursor = Some(next),
            None => return count,
        }
    }
}

pub fn forget_conversation(objects: &Objects, session: &str) -> usize {
    if session.is_empty() || session.contains('/') {
        return 0;
    }
    of_conversations().iter().map(|prefix| swept(objects, &format!("{prefix}{session}/"), &mut |_| true)).sum()
}

fn session_in<'a>(listed: &'a Listed, prefix: &str) -> Option<&'a str> {
    listed.key.strip_prefix(prefix)?.split('/').next()
}

fn forget_gone(objects: &Objects, conversations: &dyn Conversations, before: i64) -> usize {
    let mut known: HashMap<String, bool> = HashMap::new();
    let mut gone = |session: &str| {
        *known.entry(session.to_owned()).or_insert_with(|| {
            conversations.gone(session).unwrap_or_else(|error| {
                tracing::warn!(%error, "whether a conversation is gone is unknown, so its files stay");
                false
            })
        })
    };
    let mut count = 0;
    for prefix in of_conversations() {
        count += swept(objects, &prefix, &mut |listed| {
            old(listed, before) && session_in(listed, &prefix).is_some_and(&mut gone)
        });
    }
    count
}

fn old(listed: &Listed, before: i64) -> bool {
    listed.modified > 0 && listed.modified < before
}

pub fn forget(objects: &Objects, unused_for: Duration) -> usize {
    let now = jiff::Timestamp::now().as_millisecond();
    let before = now.saturating_sub(i64::try_from(unused_for.as_millis()).unwrap_or(i64::MAX));
    let loose = swept(objects, &browser(browser::LOOSE_FILES), &mut |listed| old(listed, before));
    let gone = installed().map_or(0, |conversations| forget_gone(objects, conversations.as_ref(), before));
    loose + gone
}

#[cfg(test)]
mod tests {
    use objects::Put;

    use super::*;

    #[derive(Debug)]
    struct Deleted;

    impl Conversations for Deleted {
        fn gone(&self, session: &str) -> Result<bool, String> {
            if session == "unknown" { Err("no database".into()) } else { Ok(session == "gone") }
        }
    }

    const LOOSE: &str = "browser-files/loose/external-1/none/ff/a.png";

    fn kept() -> (tempfile::TempDir, Objects) {
        let dir = tempfile::tempdir().expect("dir");
        let objects = Objects::folder(dir.path());
        for session in ["gone", "gone-too", "live", "unknown"] {
            for key in [format!("tool-results/{session}/a.txt"), format!("browser-files/conversation/{session}/none/ff/a.png")] {
                objects.now().put(&Key::new(key).expect("key"), b"x".to_vec(), Put::of("text/plain")).expect("put");
            }
        }
        objects.now().put(&Key::new(LOOSE).expect("key"), b"x".to_vec(), Put::of("text/plain")).expect("put");
        std::thread::sleep(Duration::from_millis(5));
        (dir, objects)
    }

    fn there(objects: &Objects) -> Vec<String> {
        let page = |prefix| objects.now().list(prefix, None, 100).expect("listed").objects;
        page("tool-results/").into_iter().chain(page("browser-files/")).map(|found| found.key).collect()
    }

    #[test]
    fn files_go_only_when_their_conversation_is_known_to_be_gone() {
        let (_dir, objects) = kept();
        let later = jiff::Timestamp::now().as_millisecond() + 1000;
        assert_eq!(forget_gone(&objects, &Deleted, 1), 0, "too recent");
        assert_eq!(forget_gone(&objects, &Deleted, later), 2);
        let left = there(&objects);
        assert!(left.iter().all(|key| !key.contains("/gone/")) && left.len() == 7, "{left:?}");
    }

    #[test]
    fn without_anyone_to_ask_only_files_of_no_conversation_go_and_only_when_old() {
        let (_dir, objects) = kept();
        assert_eq!(forget(&objects, Duration::from_secs(3600)), 0);
        assert_eq!(forget(&objects, Duration::ZERO), 1);
        let left = there(&objects);
        assert!(left.len() == 8 && !left.iter().any(|key| key == LOOSE), "{left:?}");
    }

    #[test]
    fn deleting_a_conversation_takes_its_files_and_no_other() {
        let (_dir, objects) = kept();
        assert_eq!(forget_conversation(&objects, "gone"), 2);
        let left = there(&objects);
        assert!(left.len() == 7 && left.iter().any(|key| key.contains("/gone-too/")), "{left:?}");
        assert_eq!(forget_conversation(&objects, "") + forget_conversation(&objects, "a/b"), 0);
    }
}
