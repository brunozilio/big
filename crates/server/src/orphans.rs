use std::time::Duration;

use objects::Objects;
use store::Store;

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn forgotten(objects: &Objects, store: &Store, id: &str, before: i64) -> Result<bool, String> {
    let said = |error: &dyn std::fmt::Display| error.to_string();
    let Some(key) = crate::attachments::find(objects, id).map_err(|error| said(&error))? else {
        store.forget_attachment(id).map_err(|error| said(&error))?;
        return Ok(false);
    };
    let meta = objects.now().head(&key).map_err(|error| said(&error))?;
    let old = meta.is_some_and(|meta| meta.modified > 0 && meta.modified < before);
    if !old || !store.abandon_attachment(id).map_err(|error| said(&error))? {
        return Ok(false);
    }
    objects.now().delete(&key).map_err(|error| said(&error))?;
    store.forget_attachment(id).map_err(|error| said(&error))?;
    Ok(true)
}

pub fn forget(objects: &Objects, store: &Store, unused_for: Duration) -> usize {
    let before = now_ms().saturating_sub(i64::try_from(unused_for.as_millis()).unwrap_or(i64::MAX));
    let unused = match store.unused_attachments() {
        Ok(unused) => unused,
        Err(error) => {
            tracing::warn!(%error, "the attachments nothing uses could not be listed");
            return 0;
        }
    };
    let mut removed = 0;
    for id in unused {
        match forgotten(objects, store, &id, before) {
            Ok(gone) => removed += usize::from(gone),
            Err(error) => tracing::warn!(%error, "an attachment nothing uses could not be removed"),
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use objects::{Key, Put};

    use super::*;

    #[test]
    fn only_what_nothing_used_for_long_enough_is_removed() {
        let data = tempfile::tempdir().expect("data");
        let (objects, store) = (Objects::folder(data.path()), Store::in_memory(0).expect("store"));
        let put = |id: &str| {
            let key = Key::of(objects::ATTACHMENTS, &[id, "a.txt"]).expect("key");
            objects.now().put(&key, b"x".to_vec(), Put::of("text/plain")).expect("put");
            key
        };
        let (unused, used, older) = (put("aa"), put("bb"), put("cc"));
        store.attachment_uploaded("aa", "ana").expect("uploaded");
        store.attachment_uploaded("bb", "ana").expect("uploaded");
        store.attachment_uploaded("dd", "ana").expect("never arrived");
        assert!(store.attachment_used("bb").expect("used"));
        assert_eq!(forget(&objects, &store, Duration::from_secs(3600)), 0, "too recent");
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(forget(&objects, &store, Duration::ZERO), 1);
        let there = |key: &Key| objects.now().head(key).expect("head").is_some();
        assert_eq!((there(&unused), there(&used), there(&older)), (false, true, true));
        assert!(store.unused_attachments().expect("unused").is_empty());
    }
}
