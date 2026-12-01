use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::kept::Kept;
use crate::manifest::{Manifest, Package, digest};

pub const LINKS: &str = "links";
const STORE: &str = "sdks";
const LOCK: &str = ".lock";
const APPLIED: &str = ".applied.json";
const STAGED: &str = ".new-";
const ASIDE: &str = ".before-";
const ABANDONED: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone)]
pub struct Local {
    data: PathBuf,
}

struct Ready<'a> {
    package: &'a Package,
    version: PathBuf,
}

fn failed(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}

fn real(folder: &Path) -> PathBuf {
    std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

impl Local {
    pub fn at(data: &Path) -> Local {
        Local { data: data.to_path_buf() }
    }

    pub fn links(&self) -> PathBuf {
        self.data.join(LINKS)
    }

    fn versions(&self, name: &str) -> PathBuf {
        self.data.join(STORE).join(name)
    }

    fn held(&self) -> Result<File, String> {
        let store = self.data.join(STORE);
        std::fs::create_dir_all(&store).map_err(failed(&store))?;
        let path = store.join(LOCK);
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(failed(&path))?;
        file.lock().map_err(failed(&path))?;
        Ok(file)
    }

    fn version_of(&self, name: &str) -> Option<String> {
        let target = std::fs::read_link(self.links().join(name)).ok()?;
        let version = target.file_name()?.to_string_lossy().into_owned();
        let inside = target.parent().map(real) == Some(real(&self.versions(name)));
        (inside && digest(&version) && target.is_dir()).then_some(version)
    }

    fn managed(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.links()) else { return Vec::new() };
        let names = entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
        names.filter(|name| !name.starts_with('.') && self.version_of(name).is_some()).collect()
    }

    pub fn apply(&self, manifest: &Manifest, kept: &Kept) -> Result<Vec<String>, String> {
        if self.stands(manifest) && self.applied().as_ref() == Some(manifest) {
            return Ok(Vec::new());
        }
        let _held = self.held()?;
        let mut ready = Vec::new();
        let mut broken = Vec::new();
        for package in &manifest.packages {
            match self.fetched(package, kept) {
                Ok(version) => ready.push(Ready { package, version }),
                Err(error) => broken.push(format!("{}: {error}", package.name)),
            }
        }
        if !broken.is_empty() {
            return Err(broken.join("; "));
        }
        let mut changed = Vec::new();
        for Ready { package, version } in &ready {
            let before = self.version_of(&package.name);
            if before.as_ref() != Some(&package.sha256) {
                self.point(&package.name, version)?;
                self.prune(package, before.as_deref());
                changed.push(package.name.clone());
            }
        }
        for name in self.managed().into_iter().filter(|name| manifest.found(name).is_none()) {
            self.removed(&name)?;
            changed.push(name);
        }
        self.note(manifest)?;
        Ok(changed)
    }

    fn note(&self, manifest: &Manifest) -> Result<(), String> {
        let path = self.data.join(STORE).join(APPLIED);
        platform::private_file::replace(&path, manifest.rendered()?.as_bytes()).map_err(failed(&path))
    }

    fn applied(&self) -> Option<Manifest> {
        let text = std::fs::read_to_string(self.data.join(STORE).join(APPLIED)).ok()?;
        Manifest::parsed(&text).ok().filter(|manifest| manifest.version > 0)
    }

    pub fn complete(&self) -> Option<Manifest> {
        self.applied().filter(|manifest| self.stands(manifest))
    }

    fn stands(&self, manifest: &Manifest) -> bool {
        manifest.packages.iter().all(|package| self.version_of(&package.name).as_ref() == Some(&package.sha256))
            && self.managed().iter().all(|name| manifest.found(name).is_some())
    }

    fn fetched(&self, package: &Package, kept: &Kept) -> Result<PathBuf, String> {
        let versions = self.versions(&package.name);
        let version = versions.join(&package.sha256);
        if version.is_dir() {
            return Ok(version);
        }
        std::fs::create_dir_all(&versions).map_err(failed(&versions))?;
        let staged = tempfile::Builder::new().prefix(STAGED).tempdir_in(&versions).map_err(failed(&versions))?;
        let archive = staged.path().join("archive");
        kept.fetch(package, &archive)?;
        let tree = staged.path().join("tree");
        std::fs::create_dir(&tree).map_err(failed(&tree))?;
        crate::unpack(&archive, &tree)?;
        content::Layer::of(&tree)?;
        std::fs::rename(&tree, &version).map_err(failed(&version))?;
        Ok(version)
    }

    fn point(&self, name: &str, target: &Path) -> Result<(), String> {
        let links = self.links();
        std::fs::create_dir_all(&links).map_err(failed(&links))?;
        let staged = tempfile::Builder::new().prefix(STAGED).tempdir_in(&links).map_err(failed(&links))?;
        let (fresh, link) = (staged.path().join(name), links.join(name));
        std::os::unix::fs::symlink(target, &fresh).map_err(failed(&fresh))?;
        let folder = std::fs::symlink_metadata(&link).is_ok_and(|meta| meta.is_dir());
        if !folder {
            return std::fs::rename(&fresh, &link).map_err(failed(&link));
        }
        let aside = tempfile::Builder::new().prefix(ASIDE).tempdir_in(&links).map_err(failed(&links))?;
        let former = aside.path().join(name);
        std::fs::rename(&link, &former).map_err(failed(&link))?;
        std::fs::rename(&fresh, &link).map_err(|error| {
            let _ = std::fs::rename(&former, &link);
            failed(&link)(error)
        })
    }

    fn removed(&self, name: &str) -> Result<(), String> {
        let link = self.links().join(name);
        std::fs::remove_file(&link).map_err(failed(&link))?;
        let versions = self.versions(name);
        std::fs::remove_dir_all(&versions).map_err(failed(&versions))
    }

    fn prune(&self, package: &Package, before: Option<&str>) {
        let versions = self.versions(&package.name);
        let Ok(entries) = std::fs::read_dir(&versions) else { return };
        let old = |path: &Path| {
            let at = std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
            at.and_then(|at| SystemTime::now().duration_since(at).ok()).is_some_and(|age| age > ABANDONED)
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let used = name == package.sha256 || Some(name.as_str()) == before;
            if path.is_dir() && !used && old(&path) {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
}
