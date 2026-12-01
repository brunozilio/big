use std::path::Path;

use packages::{Kept, Package};

use super::git;
use super::installed::{checked, inside, layer, name_from, named, short, subfolder, table, Wanted};

pub struct Deployed<'a> {
    kept: &'a Kept,
    told: &'a dyn Fn() -> Result<(), String>,
}

struct Packed {
    commit: String,
    sha256: String,
    base: bool,
}

impl<'a> Deployed<'a> {
    pub fn on(kept: &'a Kept, told: &'a dyn Fn() -> Result<(), String>) -> Self {
        Self { kept, told }
    }

    fn done(&self, line: String, version: u64) -> String {
        match (self.told)() {
            Ok(()) => format!("{line}; every server takes it (list {version})"),
            Err(error) => format!("{line}; every server takes it when it looks again (list {version}): {error}"),
        }
    }

    pub fn install(&self, wanted: &Wanted) -> Result<String, String> {
        checked(&wanted.source)?;
        if wanted.reference.starts_with('-') {
            return Err(format!("Unsupported option: {}", wanted.reference));
        }
        if !wanted.source.contains("://") && Path::new(&wanted.source).exists() {
            return Err(
                "a folder is read live from one machine, and this deployment has several servers: give a Git URL".into()
            );
        }
        let path = subfolder(&wanted.path)?.to_string_lossy().into_owned();
        let name = wanted.name.clone().unwrap_or_else(|| name_from(&wanted.source));
        let name = named(&name)?.to_owned();
        self.free(&name)?;
        let package = Package {
            name: name.clone(),
            source: wanted.source.clone(),
            reference: wanted.reference.clone(),
            path,
            ..Package::default()
        };
        let package = self.packed(package, "")?.ok_or("the revision has no commit")?;
        let commit = package.commit.clone();
        let list = self.kept.change(&mut |now| match now.found(&name) {
            Some(_) => Err(taken(&name)),
            None => Ok(Some(now.with(package.clone()))),
        })?;
        Ok(self.done(format!("{name} installed at {}", short(&commit)), list.version))
    }

    fn free(&self, name: &str) -> Result<(), String> {
        if self.kept.manifest()?.found(name).is_some() { Err(taken(name)) } else { Ok(()) }
    }

    fn packed(&self, package: Package, known: &str) -> Result<Option<Package>, String> {
        let work = tempfile::tempdir().map_err(|error| error.to_string())?;
        let Some(packed) = self.archive(&package, known, work.path())? else { return Ok(None) };
        let installed_at = jiff::Timestamp::now().to_string();
        Ok(Some(Package { commit: packed.commit, sha256: packed.sha256, base: packed.base, installed_at, ..package }))
    }

    fn archive(&self, package: &Package, known: &str, work: &Path) -> Result<Option<Packed>, String> {
        let (tree, archive, held) = (work.join("tree"), work.join("archive"), work.join("held"));
        git::clone(&package.source, &tree)?;
        let commit = git::commit_of(&tree, &package.reference)?;
        if commit == known {
            return Ok(None);
        }
        git::archived(&tree, &commit, &package.path, &archive)?;
        std::fs::create_dir(&held).map_err(|error| error.to_string())?;
        packages::unpack(&archive, &held)?;
        layer(&inside(&held, Path::new(""))?)?;
        let base = content::Layer::of(&held)?.base;
        let sha256 = self.kept.upload(&archive)?;
        Ok(Some(Packed { commit, sha256, base }))
    }

    pub fn list(&self) -> Result<String, String> {
        let manifest = self.kept.manifest()?;
        let or_dash = |text: &str| if text.is_empty() { "-".to_owned() } else { text.to_owned() };
        let rows: Vec<[String; 6]> = manifest
            .packages
            .iter()
            .map(|one| {
                [
                    one.name.clone(),
                    or_dash(short(&one.commit)),
                    or_dash(&one.reference),
                    or_dash(&one.path),
                    one.source.clone(),
                    or_dash(&one.installed_at.chars().take(10).collect::<String>()),
                ]
            })
            .collect();
        Ok(match rows.as_slice() {
            [] => "No SDK is installed.".to_owned(),
            rows => format!("{}\n\nlist {}", table(rows), manifest.version),
        })
    }

    pub fn update(&self, name: Option<&str>) -> Result<String, String> {
        let manifest = self.kept.manifest()?;
        if let Some(name) = name.filter(|name| manifest.found(name).is_none()) {
            return Err(format!("{name} is not installed"));
        }
        let wanted = manifest.packages.iter().filter(|one| name.is_none_or(|name| one.name == name));
        let (mut lines, mut broken) = (Vec::new(), Vec::new());
        for package in wanted {
            match self.updated(package) {
                Ok(line) => lines.push(line),
                Err(error) => broken.push(format!("{}: {error}", package.name)),
            }
        }
        if broken.is_empty() {
            return Ok(if lines.is_empty() { "No SDK is installed.".to_owned() } else { lines.join("\n") });
        }
        Err(lines.into_iter().chain(broken).collect::<Vec<_>>().join("\n"))
    }

    fn updated(&self, before: &Package) -> Result<String, String> {
        let name = &before.name;
        if before.bundled {
            return Ok(format!("{name} comes with the deployment, which updates it"));
        }
        let Some(after) = self.packed(before.clone(), &before.commit)? else {
            return Ok(format!("{name} is already up to date"));
        };
        let commit = after.commit.clone();
        let list = self.kept.change(&mut |now| {
            if now.found(name).map(|there| &there.sha256) != Some(&before.sha256) {
                return Err("it was changed by someone else meanwhile; run it again".to_owned());
            }
            Ok(Some(now.with(after.clone())))
        })?;
        Ok(self.done(format!("{name} updated to {}", short(&commit)), list.version))
    }

    pub fn uninstall(&self, name: &str) -> Result<String, String> {
        let list = self.kept.change(&mut |now| match now.found(name) {
            None => Err(format!("{name} is not installed")),
            Some(package) if package.bundled => Err(format!("{name} comes with the deployment, which removes it")),
            Some(_) => Ok(Some(now.without(name))),
        })?;
        Ok(self.done(format!("{name} uninstalled"), list.version))
    }

    pub fn back(&self, to: Option<u64>) -> Result<String, String> {
        let list = self.kept.back(to)?;
        Ok(self.done("the packages of before were put back".to_owned(), list.version))
    }
}

fn taken(name: &str) -> String {
    format!("{name} is already installed: run {} sdk update {name}", brand::COMMAND)
}

#[cfg(test)]
#[path = "deployed_tests.rs"]
mod tests;
