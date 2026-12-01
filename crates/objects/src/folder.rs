use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use platform::file_lock::{Exclusive, Kept};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::body::{Body, Checked, hex};
use crate::spool::{Spool, Spooled};
use crate::storage::{Got, Meta, Put, Source};
use crate::{Failure, Key, Listed, Page, Result, Span};

pub(crate) const INTERNAL: &str = ".objects";
const CHUNK: usize = 128 * 1024;
const STRIPES: u8 = 64;
const LOCK_WAIT: Duration = Duration::from_secs(60);
const OCTETS: &str = "application/octet-stream";

#[derive(Debug, Clone)]
pub(crate) struct Folder {
    root: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
struct Sidecar {
    content_type: String,
    sha256: String,
    size: u64,
    stamp: u64,
}

fn stamp(meta: &std::fs::Metadata) -> u64 {
    let since = meta.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    since.map_or(0, |since| u64::try_from(since.as_nanos()).unwrap_or(u64::MAX))
}

fn millis(meta: &std::fs::Metadata) -> i64 {
    i64::try_from(stamp(meta) / 1_000_000).unwrap_or(i64::MAX)
}

impl Folder {
    pub(crate) fn new(root: PathBuf) -> Folder {
        Folder { root }
    }

    pub(crate) fn path(&self, key: &Key) -> PathBuf {
        key.within(&self.root)
    }

    pub(crate) fn internal(&self) -> PathBuf {
        self.root.join(INTERNAL)
    }

    pub(crate) fn spool(&self) -> Result<Spool> {
        Spool::within(&self.internal().join("spool"))
    }

    fn digest_of(key: &Key) -> String {
        hex(&Sha256::digest(key.as_str().as_bytes()))
    }

    fn sidecar(&self, key: &Key) -> PathBuf {
        let digest = Folder::digest_of(key);
        self.internal().join("meta").join(&digest[..2]).join(format!("{digest}.json"))
    }

    fn lock(&self, key: &Key) -> Result<Exclusive> {
        let digest = Sha256::digest(key.as_str().as_bytes());
        let path = self.internal().join("locks").join(format!("{:02}", digest[0] % STRIPES));
        let held = Exclusive::within(&path, LOCK_WAIT, Kept::Beside)?;
        held.ok_or_else(|| Failure::transient("the object is being written by another process"))
    }

    pub(crate) fn put(&self, key: &Key, source: Source, put: &Put) -> Result<Meta> {
        let spooled = self.spooled(source)?;
        let target = self.path(key);
        let _held = self.lock(key)?;
        if put.absent && target.exists() {
            return Err(Failure::Exists);
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let (size, sha256) = (spooled.size(), spooled.sha256().to_owned());
        let written = std::fs::metadata(spooled.path())?;
        let sidecar =
            Sidecar { content_type: put.content_type.clone(), sha256: sha256.clone(), size, stamp: stamp(&written) };
        let text = serde_json::to_vec(&sidecar).map_err(Failure::permanent)?;
        platform::private_file::replace(&self.sidecar(key), &text)?;
        if put.absent {
            persisted_absent(spooled, &target)?;
        } else {
            spooled.path.persist(&target).map_err(|error| Failure::from(error.error))?;
        }
        settled(&target);
        Ok(Meta {
            size,
            content_type: put.content_type.clone(),
            sha256: Some(sha256),
            modified: millis(&written),
        })
    }

    fn spooled(&self, source: Source) -> Result<Spooled> {
        match source {
            Source::Spooled(spooled) => Ok(spooled),
            Source::Bytes(bytes) => {
                let mut spool = self.spool()?;
                spool.write(&bytes)?;
                spool.finish()
            }
        }
    }

    fn described(&self, key: &Key, found: &std::fs::Metadata) -> Meta {
        let kept = std::fs::read(self.sidecar(key)).ok().and_then(|text| serde_json::from_slice::<Sidecar>(&text).ok());
        let kept = kept.filter(|kept| kept.size == found.len() && kept.stamp == stamp(found));
        Meta {
            size: found.len(),
            content_type: kept.as_ref().map_or_else(|| OCTETS.to_owned(), |kept| kept.content_type.clone()),
            sha256: kept.map(|kept| kept.sha256),
            modified: millis(found),
        }
    }

    pub(crate) fn head(&self, key: &Key) -> Result<Meta> {
        let found = std::fs::metadata(self.path(key))?;
        if !found.is_file() {
            return Err(Failure::Missing);
        }
        Ok(self.described(key, &found))
    }

    pub(crate) fn get(&self, key: &Key, span: Option<Span>) -> Result<Got> {
        let mut file = std::fs::File::open(self.path(key))?;
        let found = file.metadata()?;
        if !found.is_file() {
            return Err(Failure::Missing);
        }
        let meta = self.described(key, &found);
        let (start, size) = match span {
            Some(span) if span.start > span.end || span.end >= meta.size => {
                return Err(Failure::permanent("the range is outside the object"));
            }
            Some(span) => (span.start, span.end - span.start + 1),
            None => (0, meta.size),
        };
        file.seek(SeekFrom::Start(start))?;
        let expected = meta.sha256.clone().filter(|_| span.is_none());
        let (sender, body) = Body::channel();
        crate::storage::runtime().spawn_blocking(move || {
            let mut checked = Checked::new(expected, size);
            let outcome = pumped(&mut file, size, &mut checked, &sender);
            let outcome = outcome.and_then(|open| if open { checked.whole() } else { Ok(()) });
            if let Err(error) = outcome {
                let _ = sender.blocking_send(Err(error));
            }
        });
        Ok(Got { meta, span, body })
    }

    pub(crate) fn delete(&self, key: &Key) -> Result<bool> {
        let _held = self.lock(key)?;
        let target = self.path(key);
        let removed = match std::fs::remove_file(&target) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.into()),
        };
        let _ = std::fs::remove_file(self.sidecar(key));
        let space = self.root.join(key.space());
        for parent in target.ancestors().skip(1).take_while(|parent| parent.starts_with(&space) && *parent != space) {
            if std::fs::remove_dir(parent).is_err() {
                break;
            }
        }
        Ok(removed)
    }

    pub(crate) fn list(&self, prefix: &str, cursor: Option<&str>, limit: u32) -> Result<Page> {
        let (folder, _) = prefix.rsplit_once('/').ok_or_else(|| Failure::permanent("a listing needs a space"))?;
        let mut keys = Vec::new();
        walked(&self.root, &self.root.join(folder), &mut keys)?;
        keys.retain(|key| key.as_str().starts_with(prefix) && cursor.is_none_or(|cursor| key.as_str() > cursor));
        keys.sort();
        let most = usize::try_from(limit.max(1)).unwrap_or(usize::MAX);
        let more = keys.len() > most;
        keys.truncate(most);
        let cursor = keys.last().filter(|_| more).map(|key| key.as_str().to_owned());
        let objects = keys.iter().filter_map(|key| {
            let found = std::fs::metadata(self.path(key)).ok()?;
            Some(Listed { key: key.as_str().to_owned(), size: found.len(), modified: millis(&found) })
        });
        Ok(Page { objects: objects.collect(), cursor })
    }

    pub(crate) fn keys(&self, space: &str) -> Result<Vec<Key>> {
        let mut keys = Vec::new();
        walked(&self.root, &self.root.join(space), &mut keys)?;
        keys.sort();
        Ok(keys)
    }

    pub(crate) fn unused_since(&self, space: &str, moment: SystemTime) -> Result<usize> {
        let mut removed = 0;
        for key in self.keys(space)? {
            let path = self.path(&key);
            let old = std::fs::metadata(&path).and_then(|found| found.modified()).is_ok_and(|used| used < moment);
            if old && std::fs::remove_file(&path).is_ok() {
                removed += 1;
                let space = self.root.join(space);
                for parent in path.ancestors().skip(1).take_while(|parent| *parent != space) {
                    if std::fs::remove_dir(parent).is_err() {
                        break;
                    }
                }
            }
        }
        Ok(removed)
    }
}

fn persisted_absent(spooled: Spooled, target: &Path) -> Result<()> {
    match spooled.path.persist_noclobber(target) {
        Ok(()) => Ok(()),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Err(Failure::Exists),
        Err(error) => {
            error.path.persist(target).map_err(|error| Failure::from(error.error))?;
            Ok(())
        }
    }
}

fn settled(target: &Path) {
    if let Some(parent) = target.parent()
        && let Ok(folder) = std::fs::File::open(parent)
    {
        let _ = folder.sync_all();
    }
}

fn pumped(
    file: &mut std::fs::File,
    size: u64,
    checked: &mut Checked,
    sender: &tokio::sync::mpsc::Sender<Result<Bytes>>,
) -> Result<bool> {
    while checked.seen() < size {
        let room = usize::try_from(size - checked.seen()).unwrap_or(CHUNK).min(CHUNK);
        let mut buffer = vec![0_u8; room];
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        buffer.truncate(read);
        checked.take(&buffer);
        if sender.blocking_send(Ok(Bytes::from(buffer))).is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn walked(root: &Path, folder: &Path, keys: &mut Vec<Key>) -> Result<()> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walked(root, &entry.path(), keys)?;
        } else if kind.is_file()
            && let Ok(inner) = entry.path().strip_prefix(root)
            && let Some(parts) = inner.iter().map(|part| part.to_str()).collect::<Option<Vec<&str>>>()
            && let Ok(key) = Key::new(parts.join("/"))
        {
            keys.push(key);
        }
    }
    Ok(())
}
