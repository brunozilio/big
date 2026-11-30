use std::path::{Path, PathBuf};

pub fn relink(links: &Path) -> usize {
    content::relink(content::linked_roots(links))
}

pub fn configure() -> Result<brand::live::Changed, String> {
    content::config::texts().map(|texts| brand::live::load(&texts))
}

pub fn watched(links: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut roots: Vec<PathBuf> = content::linked_roots(links).into_iter().map(|layer| layer.root).collect();
    roots.extend(content::folder());
    roots.extend(content::repository_root().map(std::path::Path::to_path_buf));
    if content::mode() == content::Mode::Live {
        roots.push(content::live_root().to_path_buf());
    }
    let mut files = content::config::files();
    if let Ok(entries) = std::fs::read_dir(links) {
        files.extend(entries.flatten().map(|entry| entry.path()));
    }
    files.push(links.to_path_buf());
    (roots, files)
}
