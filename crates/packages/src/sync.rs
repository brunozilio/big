use std::path::Path;
use std::sync::Mutex;

use crate::kept::Kept;
use crate::local::Local;
use crate::manifest::Manifest;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    pub version: u64,
    pub print: String,
    pub changed: Vec<String>,
}

#[derive(Debug)]
pub struct Packages {
    kept: Kept,
    local: Local,
    current: Mutex<Manifest>,
}

impl Packages {
    pub fn new(kept: Kept, data: &Path) -> Packages {
        Packages { kept, local: Local::at(data), current: Mutex::default() }
    }

    pub fn already_here(&self) -> Option<Synced> {
        let manifest = self.local.complete()?;
        let mut current = self.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *current = manifest;
        Some(Synced { version: current.version, print: current.print(), changed: Vec::new() })
    }

    pub fn sync(&self) -> Result<Synced, String> {
        let mut current = self.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let manifest = self.kept.manifest()?;
        if manifest.version < current.version {
            return Err(format!("the storage lists version {} of the packages, older than {}", manifest.version, current.version));
        }
        let changed = if manifest.version == 0 { Vec::new() } else { self.local.apply(&manifest, &self.kept)? };
        *current = manifest;
        Ok(Synced { version: current.version, print: current.print(), changed })
    }
}
