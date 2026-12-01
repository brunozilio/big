use agent_engine::tools::agent_file;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

pub type Builtin = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Repo,
    Factory,
    User,
    Builtin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub path: String,
    pub origin: Origin,
    pub text: String,
}

#[derive(Clone)]
pub struct Resources {
    layers: Vec<(Origin, PathBuf)>,
    chain: Vec<String>,
    user: Option<PathBuf>,
    builtin: Builtin,
    listed: Option<Vec<String>>,
}

pub const FACTORIES: &str = "factories";

pub const FACTORY_FILE: &str = "factory";

const MOST_ANCESTORS: usize = 16;

impl fmt::Debug for Resources {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Resources").field("layers", &self.layers).finish_non_exhaustive()
    }
}

impl Resources {
    pub fn standard(repo: Option<&Path>) -> Resources {
        content::install_once();
        let builtin: Builtin = Arc::new(content::builtin_text);
        Resources { listed: None, ..Resources::new(repo.map(|repo| repo.join(brand::DIR)), content::home(), builtin) }
    }

    pub fn new(repo_dir: Option<PathBuf>, user_dir: Option<PathBuf>, builtin: Builtin) -> Resources {
        let repos: Vec<PathBuf> = repo_dir.into_iter().collect();
        let (layers, chain) = layered(&repos, user_dir.as_deref());
        Resources { layers, chain, user: user_dir, builtin, listed: Some(Vec::new()) }
    }

    #[must_use]
    pub fn in_repos(&self, repos: &[PathBuf]) -> Resources {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let own = repos.iter().map(|repo| repo.join(brand::DIR));
        let shared = self.layers.iter().filter(|(origin, _)| *origin == Origin::Repo).map(|(_, dir)| dir.clone());
        for dir in own.chain(shared) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        let (layers, chain) = layered(&dirs, self.user.as_deref());
        Resources {
            layers,
            chain,
            user: self.user.clone(),
            builtin: Arc::clone(&self.builtin),
            listed: self.listed.clone(),
        }
    }

    pub fn chain(&self) -> &[String] {
        &self.chain
    }

    pub fn factory_dir(&self, name: &str) -> Option<PathBuf> {
        self.user.as_ref().map(|user| user.join(FACTORIES).join(name))
    }

    pub fn repo_dir(&self) -> Option<&Path> {
        self.layers.iter().find(|(origin, _)| *origin == Origin::Repo).map(|(_, dir)| dir.as_path())
    }

    pub fn layer_dirs(&self) -> impl Iterator<Item = (Origin, &Path)> {
        self.layers.iter().map(|(origin, dir)| (*origin, dir.as_path()))
    }

    #[must_use]
    pub fn listing(mut self, builtin_paths: Vec<String>) -> Resources {
        self.listed = Some(builtin_paths);
        self
    }

    fn shipped(&self) -> Vec<String> {
        match &self.listed {
            Some(listed) => listed.clone(),
            None => content::paths().into_iter().map(str::to_owned).collect(),
        }
    }

    pub fn workflows(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut add = |file: &str| {
            let Some(name) = file.strip_suffix(".ts").or_else(|| file.strip_suffix(".js")) else { return };
            if !name.contains('/') && !name.ends_with(".d") && !name.ends_with(".test") && !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        };
        for (_, dir) in &self.layers {
            let Ok(entries) = std::fs::read_dir(dir.join("workflows")) else { continue };
            for entry in entries.flatten() {
                add(&entry.file_name().to_string_lossy());
            }
        }
        self.shipped().iter().filter_map(|path| path.strip_prefix("workflows/")).for_each(&mut add);
        names
    }

    pub fn skills(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut add = |name: &str| {
            if !name.is_empty() && !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        };
        for (_, dir) in &self.layers {
            let Ok(entries) = std::fs::read_dir(dir.join("skills")) else { continue };
            for entry in entries.flatten().filter(|entry| entry.path().is_dir()) {
                add(&entry.file_name().to_string_lossy());
            }
        }
        for path in self.shipped().iter().filter_map(|path| path.strip_prefix("skills/")) {
            if let Some((name, _)) = path.split_once('/') {
                add(name);
            }
        }
        names
    }

    pub fn agents(&self) -> std::collections::BTreeSet<String> {
        let mut names = std::collections::BTreeSet::new();
        let mut add = |file: &str| {
            let name = agent_file::EXTENSIONS.iter().find_map(|ext| file.strip_suffix(ext)?.strip_suffix('.'));
            names.extend(name.filter(|name| !name.contains(['/', '.'])).map(str::to_owned));
        };
        for (_, dir) in &self.layers {
            let Ok(entries) = std::fs::read_dir(dir.join("agents")) else { continue };
            for entry in entries.flatten() {
                add(&entry.file_name().to_string_lossy());
            }
        }
        self.shipped().iter().filter_map(|path| path.strip_prefix("agents/")).for_each(&mut add);
        names
    }

    pub fn find(&self, path: &str) -> Option<Resource> {
        self.first(&[path])
    }

    fn first(&self, candidates: &[&str]) -> Option<Resource> {
        for (origin, dir) in &self.layers {
            for path in candidates {
                if let Some(text) = content::user_text(Some(dir), path) {
                    return Some(Resource { path: (*path).to_owned(), origin: *origin, text });
                }
            }
        }
        candidates.iter().find_map(|path| {
            (self.builtin)(path).map(|text| Resource { path: (*path).to_owned(), origin: Origin::Builtin, text })
        })
    }

    pub fn script(&self, base: &str) -> Option<Resource> {
        script_candidates(base).iter().find_map(|candidate| self.find(candidate))
    }

    pub fn agent(&self, name: &str) -> Option<Resource> {
        let paths: Vec<String> = agent_file::EXTENSIONS.iter().map(|ext| format!("agents/{name}.{ext}")).collect();
        let candidates: Vec<&str> = paths.iter().map(String::as_str).collect();
        let found = self.first(&candidates)?;
        let modules = || crate::bundle::Layers(self).modules(&[&found.path]);
        match agent_file::markdown_from(&found.path, &found.text, modules, &self.runs_from(&found)) {
            Ok(text) => Some(Resource { text, ..found }),
            Err(error) => {
                tracing::error!(%error, path = found.path, "the agent does not load");
                None
            }
        }
    }

    fn runs_from(&self, found: &Resource) -> String {
        let runs = self.on_disk(found);
        let roots = content::Roots(self.layers.iter().map(|(_, dir)| dir.clone()).collect());
        content::scoped(&runs, &roots, &found.path)
    }

    fn on_disk(&self, found: &Resource) -> String {
        if found.origin == Origin::Builtin {
            return format!("{}{}", agent_engine::hooks::BUILTIN_SCRIPT, found.path);
        }
        self.layers
            .iter()
            .filter(|(origin, _)| *origin == found.origin)
            .filter_map(|(_, dir)| content::override_path(dir, &found.path))
            .find(|file| file.is_file())
            .map_or_else(|| found.path.clone(), |file| file.display().to_string())
    }

    pub fn workflow(&self, name: &str) -> Option<Resource> {
        self.script(&format!("workflows/{name}"))
    }
}

fn layered(repos: &[PathBuf], user: Option<&Path>) -> (Vec<(Origin, PathBuf)>, Vec<String>) {
    let mut layers: Vec<(Origin, PathBuf)> = repos.iter().map(|dir| (Origin::Repo, dir.clone())).collect();
    let mut chain: Vec<String> = Vec::new();
    if let Some(user) = user {
        let mut next = repos.iter().find_map(|dir| named(dir)).or_else(|| named(user));
        while let Some(name) = next.take() {
            if chain.contains(&name) || chain.len() >= MOST_ANCESTORS {
                break;
            }
            let place = user.join(FACTORIES).join(&name);
            next = named(&place);
            layers.push((Origin::Factory, place));
            chain.push(name);
        }
        layers.push((Origin::User, user.to_path_buf()));
    }
    (layers, chain)
}

fn named(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(FACTORY_FILE)).ok()?;
    let name = text.trim();
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    (plain && !name.starts_with('.')).then(|| name.to_owned())
}

pub struct Shadowed {
    pub workflow: String,
    pub kept: PathBuf,
    pub hidden: PathBuf,
}

pub fn shadowed(repos: &[PathBuf]) -> Vec<Shadowed> {
    let mut first: Vec<(String, PathBuf)> = Vec::new();
    let mut found = Vec::new();
    for repo in repos {
        let mut names: Vec<String> = Vec::new();
        let Ok(entries) = std::fs::read_dir(repo.join(brand::DIR).join("workflows")) else { continue };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let Some(name) = file.strip_suffix(".ts").or_else(|| file.strip_suffix(".js")) else { continue };
            if !name.ends_with(".d") && !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        for name in names {
            match first.iter().find(|(known, _)| *known == name) {
                Some((_, kept)) => found.push(Shadowed { workflow: name, kept: kept.clone(), hidden: repo.clone() }),
                None => first.push((name, repo.clone())),
            }
        }
    }
    found
}

pub use content::script_candidates;
