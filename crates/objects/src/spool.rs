use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};
use tempfile::{NamedTempFile, TempPath};

use crate::Result;
use crate::body::hex;

#[derive(Debug)]
pub struct Spool {
    file: NamedTempFile,
    digest: Sha256,
    size: u64,
}

#[derive(Debug)]
pub struct Spooled {
    pub(crate) path: TempPath,
    size: u64,
    sha256: String,
}

impl Spool {
    pub(crate) fn within(folder: &Path) -> Result<Spool> {
        std::fs::create_dir_all(folder)?;
        Ok(Spool { file: NamedTempFile::new_in(folder)?, digest: Sha256::new(), size: 0 })
    }

    pub fn write(&mut self, chunk: &[u8]) -> Result<()> {
        self.file.write_all(chunk)?;
        self.digest.update(chunk);
        self.size += chunk.len() as u64;
        Ok(())
    }

    pub fn copy(&mut self, from: &mut dyn std::io::Read, most: u64) -> Result<bool> {
        let mut buffer = vec![0_u8; 256 * 1024];
        loop {
            let read = from.read(&mut buffer)?;
            if read == 0 {
                return Ok(true);
            }
            if self.size + read as u64 > most {
                return Ok(false);
            }
            self.write(&buffer[..read])?;
        }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn finish(self) -> Result<Spooled> {
        self.file.as_file().sync_all()?;
        Ok(Spooled { path: self.file.into_temp_path(), size: self.size, sha256: hex(&self.digest.finalize()) })
    }
}

impl Spooled {
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub(crate) fn forget_older(folder: &Path, moment: std::time::SystemTime) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|found| found.modified()).is_ok_and(|at| at < moment);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
