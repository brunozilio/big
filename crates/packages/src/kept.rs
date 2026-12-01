use std::path::Path;

use objects::{Failure, Key, Objects, Put};

use crate::manifest::{Manifest, Package, digest};

pub const SPACE: &str = "packages";
const MANIFESTS: &str = "packages/manifests/";
const MOST_MANIFEST: u64 = 4 * 1024 * 1024;
const TRIES: usize = 8;
const PAGE: u32 = 1000;

#[derive(Debug, Clone)]
pub struct Kept {
    objects: Objects,
}

pub type Change<'a> = &'a mut dyn FnMut(&Manifest) -> Result<Option<Vec<Package>>, String>;

fn told(failure: Failure) -> String {
    match failure {
        Failure::Auth(why) => format!("this server may not change what the deployment installs: {why}"),
        other => other.to_string(),
    }
}

fn listed(version: u64) -> Result<Key, String> {
    Key::new(format!("{MANIFESTS}{version:012}.json")).map_err(|error| error.to_string())
}

fn archived(sha256: &str) -> Result<Key, String> {
    Key::new(format!("{SPACE}/archives/{sha256}.tar.gz")).map_err(|error| error.to_string())
}

pub(crate) fn digest_of(path: &Path) -> Result<String, String> {
    platform::crypto::file_sha256(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn most_archive() -> u64 {
    brand::content::PACKAGE_DOWNLOAD_MOST_MB.number(1..=1_048_576, 512) << 20
}

fn fits(size: u64) -> Result<(), String> {
    let most = most_archive();
    if size > most { Err(format!("its archive has {size} bytes and the most is {most}")) } else { Ok(()) }
}

impl Kept {
    pub fn on(objects: Objects) -> Kept {
        Kept { objects }
    }

    pub fn versions(&self) -> Result<Vec<u64>, String> {
        let mut found = Vec::new();
        let mut cursor = None;
        loop {
            let page = self.objects.now().list(MANIFESTS, cursor.as_deref(), PAGE).map_err(|error| error.to_string())?;
            found.extend(page.objects.iter().filter_map(|one| {
                one.key.strip_prefix(MANIFESTS)?.strip_suffix(".json")?.parse::<u64>().ok()
            }));
            cursor = page.cursor;
            if cursor.is_none() {
                found.sort_unstable();
                return Ok(found);
            }
        }
    }

    pub fn manifest(&self) -> Result<Manifest, String> {
        match self.versions()?.last() {
            Some(version) => self.at(*version),
            None => Ok(Manifest::default()),
        }
    }

    pub fn at(&self, version: u64) -> Result<Manifest, String> {
        let read = self.objects.now().read(&listed(version)?, MOST_MANIFEST).map_err(|error| error.to_string())?;
        let bytes = read.ok_or_else(|| format!("the list of packages {version} is not kept any more"))?;
        let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
        let manifest = Manifest::parsed(&text)?;
        if manifest.version != version {
            return Err(format!("the list of packages {version} says it is {}", manifest.version));
        }
        Ok(manifest)
    }

    pub fn change(&self, change: Change<'_>) -> Result<Manifest, String> {
        for _ in 0..TRIES {
            let before = self.manifest()?;
            let Some(packages) = change(&before)? else { return Ok(before) };
            let next = Manifest { version: before.version + 1, packages };
            let put = Put::of("application/json").if_absent();
            match self.objects.now().put(&listed(next.version)?, next.rendered()?.into_bytes(), put) {
                Ok(_) => {
                    self.forget_older();
                    return Ok(next);
                }
                Err(Failure::Exists) => continue,
                Err(error) => return Err(told(error)),
            }
        }
        Err("the installed packages keep being changed by someone else; try again later".to_owned())
    }

    pub fn back(&self, to: Option<u64>) -> Result<Manifest, String> {
        let versions = self.versions()?;
        let current = versions.last().copied().ok_or("no package is installed")?;
        let wanted = match to {
            Some(version) => version,
            None => versions.iter().rev().nth(1).copied().ok_or("there is no earlier list of packages to go back to")?,
        };
        let former = self.at(wanted)?;
        for package in &former.packages {
            let there = self.objects.now().head(&archived(&package.sha256)?).map_err(|error| error.to_string())?;
            if there.is_none() {
                return Err(format!("the archive of {} at version {wanted} is not kept any more", package.name));
            }
        }
        self.change(&mut |now| {
            if now.version != current {
                return Err("the installed packages were changed by someone else meanwhile; try again".to_owned());
            }
            Ok((now.packages != former.packages).then(|| former.packages.clone()))
        })
    }

    pub fn upload(&self, archive: &Path) -> Result<String, String> {
        let mut file = std::fs::File::open(archive).map_err(|error| format!("{}: {error}", archive.display()))?;
        let mut spool = self.objects.spool().map_err(|error| error.to_string())?;
        fits(file.metadata().map_err(|error| error.to_string())?.len())?;
        spool.copy(&mut file, most_archive()).map_err(|error| error.to_string())?;
        let spooled = spool.finish().map_err(|error| error.to_string())?;
        let sha256 = spooled.sha256().to_owned();
        let put = Put::of("application/gzip").if_absent();
        match self.objects.now().put(&archived(&sha256)?, spooled, put) {
            Ok(_) | Err(Failure::Exists) => Ok(sha256),
            Err(error) => Err(told(error)),
        }
    }

    pub(crate) fn fetch(&self, package: &Package, to: &Path) -> Result<(), String> {
        if !digest(&package.sha256) {
            return Err(format!("{} is not a digest", package.sha256));
        }
        let key = archived(&package.sha256)?;
        let size = self.objects.now().head(&key).map_err(|error| error.to_string())?.map_or(0, |found| found.size);
        fits(size)?;
        if !self.objects.now().fetch(&key, to).map_err(|error| error.to_string())? {
            return Err("its archive is not in the storage".to_owned());
        }
        fits(std::fs::metadata(to).map_err(|error| error.to_string())?.len())?;
        let found = digest_of(to)?;
        if found != package.sha256 {
            return Err(format!("its archive does not match its digest: it is {found}"));
        }
        Ok(())
    }

    fn forget_older(&self) {
        let Ok(versions) = self.versions() else { return };
        let old = versions.len().saturating_sub(brand::content::PACKAGE_LISTS_KEPT.count(2..=100_000, 50));
        for version in versions.iter().take(old) {
            let gone = listed(*version).and_then(|key| self.objects.now().delete(&key).map_err(told));
            if let Err(error) = gone {
                tracing::debug!(%error, version, "an old list of packages was left");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_too_big_is_neither_sent_nor_brought() {
        let folder = tempfile::tempdir().expect("folder");
        let objects = Objects::folder(folder.path());
        let sha256 = "0".repeat(64);
        let key = archived(&sha256).expect("key");
        objects.now().put(&key, b"small".to_vec(), Put::of("application/gzip")).expect("put");
        let stored = walk(folder.path()).into_iter().find(|path| path.ends_with(format!("{sha256}.tar.gz"))).expect("file");
        std::fs::File::options().write(true).open(&stored).expect("open").set_len(most_archive() + 1).expect("grown");
        let package = Package { sha256, ..Package::default() };
        let to = folder.path().join("to");
        let told = Kept::on(objects.clone()).fetch(&package, &to).expect_err("too big");
        assert!(told.contains("bytes"), "{told}");
        assert!(!to.exists(), "nothing was brought");
        assert!(Kept::on(objects).upload(&stored).is_err());
    }

    fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
        let listed = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path());
        listed.flat_map(|path| if path.is_dir() { walk(&path) } else { vec![path] }).collect()
    }
}
