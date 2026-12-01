use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use tempfile::NamedTempFile;

use crate::git::Git;
use crate::look::One;
use crate::manifest::{Kind, Manifest, VERSION};
use crate::{Problem, Result, Seen};

const MOST_MANIFEST: u64 = 64 * 1024 * 1024;

#[derive(Debug)]
pub struct Kept {
    pub manifest: Manifest,
    pub file: NamedTempFile,
    pub size: u64,
}

fn pack(one: &One, file: &File, most: u64) -> Result<u64> {
    let mut asked = String::new();
    for tip in &one.tips {
        asked.push_str(tip);
        asked.push('\n');
    }
    for tip in &one.without {
        asked.push('^');
        asked.push_str(tip);
        asked.push('\n');
    }
    let git = match one.part.kind {
        Kind::Plain => one.shadow.git(),
        _ => Git::at(&one.folder).with("GIT_ALTERNATE_OBJECT_DIRECTORIES", one.shadow.objects()),
    };
    git.written_to(
        &["pack-objects", "--revs", "--stdout", "--quiet", "--delta-base-offset", "--threads=2"],
        asked.into_bytes(),
        file,
        most,
    )
}

pub fn save(seen: Seen, room: &Path, most: u64) -> Result<Kept> {
    platform::confine::passable_dir(room)?;
    let mut manifest = seen.manifest.clone();
    let mut packs = Vec::new();
    let mut spent = 0;
    for (at, one) in seen.parts.iter().enumerate() {
        let file = NamedTempFile::new_in(room)?;
        let size = pack(one, file.as_file(), most.saturating_sub(spent))?;
        spent += size;
        if let Some(part) = manifest.parts.get_mut(at) {
            part.pack = size;
        }
        packs.push(file);
    }
    let text = serde_json::to_vec(&manifest).map_err(std::io::Error::other)?;
    let mut file = NamedTempFile::new_in(room)?;
    file.write_all(&(text.len() as u64).to_be_bytes())?;
    file.write_all(&text)?;
    for pack in &mut packs {
        pack.as_file_mut().seek(SeekFrom::Start(0))?;
        std::io::copy(pack.as_file_mut(), file.as_file_mut())?;
    }
    file.as_file_mut().flush()?;
    file.as_file_mut().seek(SeekFrom::Start(0))?;
    let size = file.as_file().metadata()?.len();
    Ok(Kept { manifest, file, size })
}

pub fn manifest(path: &Path) -> Result<Manifest> {
    read(path).map(|(manifest, _)| manifest)
}

pub(crate) fn read(path: &Path) -> Result<(Manifest, File)> {
    let mut file = File::open(path)?;
    let mut size = [0_u8; 8];
    file.read_exact(&mut size)?;
    let size = u64::from_be_bytes(size);
    if size > MOST_MANIFEST {
        return Err(Problem::Refused("what was saved cannot be read".into()));
    }
    let mut text = vec![0_u8; usize::try_from(size).unwrap_or(0)];
    file.read_exact(&mut text)?;
    let manifest: Manifest = serde_json::from_slice(&text).map_err(std::io::Error::other)?;
    if manifest.version != VERSION {
        return Err(Problem::Refused("what was saved is from another version".into()));
    }
    Ok((manifest, file))
}

pub(crate) fn pack_in(file: &mut File, size: u64, room: &Path) -> Result<File> {
    let mut pack = tempfile::tempfile_in(room)?;
    let copied = std::io::copy(&mut file.take(size), &mut pack)?;
    if copied != size {
        return Err(Problem::Refused("what was saved is cut short".into()));
    }
    pack.seek(SeekFrom::Start(0))?;
    Ok(pack)
}
