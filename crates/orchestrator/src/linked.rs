use std::path::{Path, PathBuf};

pub fn relink(links: &Path) -> usize {
    content::relink(content::linked_roots(links))
}

pub fn watched(links: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut roots: Vec<PathBuf> = content::linked_roots(links).into_iter().map(|layer| layer.root).collect();
    roots.extend(content::folder());
    let mut files = content::config::files();
    if let Ok(entries) = std::fs::read_dir(links) {
        files.extend(entries.flatten().map(|entry| entry.path()));
    }
    files.push(links.to_path_buf());
    (roots, files)
}
