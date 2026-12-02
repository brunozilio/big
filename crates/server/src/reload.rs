use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::backend::Backend;
use crate::state::Ctx;

pub const LINKS_FOLDER: &str = "links";
const SKIPPED: [&str; 2] = ["node_modules", "target"];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Reloaded {
    pub links: usize,
    pub providers: usize,
    pub connectors: usize,
    pub models: usize,
    pub changed: Vec<String>,
    pub restart: Vec<String>,
}

pub fn reload(backend: &Backend) -> Reloaded {
    let settings = orchestrator::linked::configure().unwrap_or_else(|error| {
        tracing::warn!(%error, "the configuration stays as it was");
        brand::live::Changed::default()
    });
    let links = orchestrator::linked::relink(&backend.data.join(LINKS_FOLDER));
    let providers = app::reload_providers();
    let connectors = backend.connectors.reload();
    if let Err(error) = backend.orchestrator.refresh() {
        tracing::warn!(%error, "the workflows stay as they were");
    }
    let models = match backend.client.models() {
        Ok(models) => {
            let count = models.len();
            if let Some(engine) = &backend.engine {
                engine.remember(models);
            }
            count
        }
        Err(error) => {
            tracing::warn!(%error, "the models could not be listed again after a reload");
            0
        }
    };
    let (changed, restart) = (settings.applied, settings.restart);
    let reloaded = Reloaded { links, providers, connectors, models, changed, restart };
    tracing::info!(?reloaded, "the content was loaded again");
    reloaded
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fingerprint {
    places: u64,
    files: u64,
    bytes: u64,
    newest: u128,
}

fn walk(dir: &Path, print: &mut Fingerprint) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || SKIPPED.contains(&name.as_str()) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(entry.path()) else { continue };
        if meta.is_dir() {
            walk(&entry.path(), print);
        } else {
            note(&meta, print);
        }
    }
}

fn note(meta: &std::fs::Metadata, print: &mut Fingerprint) {
    let changed = meta.modified().ok().and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok());
    print.files += 1;
    print.bytes += meta.len();
    print.newest = print.newest.max(changed.map_or(0, |since| since.as_nanos()));
}

fn placed(roots: &[PathBuf]) -> u64 {
    let mut hasher = DefaultHasher::new();
    roots.hash(&mut hasher);
    hasher.finish()
}

pub fn fingerprint(roots: &[PathBuf], files: &[PathBuf]) -> Fingerprint {
    let mut print = Fingerprint { places: placed(roots), ..Fingerprint::default() };
    for root in roots {
        walk(root, &mut print);
    }
    for file in files {
        if let Ok(meta) = std::fs::metadata(file) {
            note(&meta, &mut print);
        }
    }
    print
}

fn watched(data: &Path, repo: Option<&Path>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut roots, files) = orchestrator::linked::watched(&data.join(LINKS_FOLDER));
    for folder in ["workflows", "agents"] {
        roots.extend(repo.map(|repo| repo.join(brand::DIR).join(folder)));
    }
    (roots, files)
}

fn every() -> Option<Duration> {
    let seconds: u64 = brand::content::RELOAD_SECONDS.trim().parse().unwrap_or(0);
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

pub async fn watch_loop(ctx: Ctx) {
    let Some(every) = every() else { return };
    let data = ctx.backend.data.clone();
    let repo = ctx.backend.orchestrator.directory();
    let printed = move || {
        let (roots, files) = watched(&data, repo.as_deref());
        fingerprint(&roots, &files)
    };
    let mut last = tokio::task::spawn_blocking(printed.clone()).await.unwrap_or_default();
    let mut stable: Option<Fingerprint> = None;
    loop {
        tokio::time::sleep(every).await;
        let now = tokio::task::spawn_blocking(printed.clone()).await.unwrap_or(last);
        if now == last {
            stable = None;
            continue;
        }
        if stable.is_some_and(|seen| seen == now) {
            last = now;
            stable = None;
            let backend = ctx.backend.clone();
            let _ = tokio::task::spawn_blocking(move || reload(&backend)).await;
        } else {
            stable = Some(now);
            last = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_inside_a_watched_folder_changes_the_fingerprint_and_its_dependencies_do_not() {
        let base = tempfile::tempdir().expect("folder");
        let root = base.path().join("content");
        std::fs::create_dir_all(root.join("node_modules/x")).expect("dir");
        std::fs::create_dir_all(root.join("providers/local")).expect("dir");
        std::fs::write(root.join("providers/local/index.ts"), "a").expect("write");
        let config = base.path().join("config.toml");
        let roots = [root.clone()];
        let first = fingerprint(&roots, std::slice::from_ref(&config));
        std::fs::write(root.join("node_modules/x/index.js"), "ignored").expect("write");
        assert_eq!(fingerprint(&roots, std::slice::from_ref(&config)), first);
        std::fs::write(root.join("providers/local/index.ts"), "ab").expect("write");
        let edited = fingerprint(&roots, std::slice::from_ref(&config));
        assert_ne!(edited, first);
        std::fs::write(&config, "[llm.local]\ntemperature = \"0.2\"\n").expect("write");
        assert_ne!(fingerprint(&roots, std::slice::from_ref(&config)), edited);
    }

    #[test]
    fn an_sdk_that_is_installed_swapped_or_uninstalled_changes_the_fingerprint() {
        let data = tempfile::tempdir().expect("folder");
        let print = || {
            let (roots, files) = watched(data.path(), None);
            fingerprint(&roots, &files)
        };
        let at = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
        for version in ["one", "two"] {
            let agents = data.path().join("sdks/flow").join(version).join("agents");
            std::fs::create_dir_all(&agents).expect("dir");
            let file = std::fs::File::create(agents.join("a.ts")).expect("file");
            file.set_modified(at).expect("time");
        }
        let point = |version: &str| {
            let (links, fresh) = (data.path().join(LINKS_FOLDER), data.path().join("fresh"));
            std::fs::create_dir_all(&links).expect("links");
            std::os::unix::fs::symlink(data.path().join("sdks/flow").join(version), &fresh).expect("link");
            std::fs::rename(&fresh, links.join("flow")).expect("swap");
        };
        let before = print();
        point("one");
        let installed = print();
        assert_ne!(installed, before, "the links folder did not exist");
        point("two");
        let swapped = print();
        assert_ne!(swapped.places, installed.places, "the same files in another checkout");
        std::fs::remove_file(data.path().join(LINKS_FOLDER).join("flow")).expect("uninstall");
        assert_ne!(print(), swapped);
    }
}
