use std::path::{Path, PathBuf};

use super::place::{Layer, linked_layers};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Home {
    Linked(PathBuf),
    Platform,
    Own,
}

fn shipping<'a>(layers: &'a [Layer], path: &str) -> impl Iterator<Item = (&'a Layer, PathBuf)> {
    layers.iter().filter_map(move |layer| Some((layer, layer.file(path)?))).filter(|(_, file)| file.is_file())
}

fn home_in(layers: &[Layer], path: &str) -> Home {
    match shipping(layers, path).next() {
        Some((layer, _)) => Home::Linked(layer.root.clone()),
        None if super::place::platform(path).is_some() => Home::Platform,
        None => Home::Own,
    }
}

fn contested_in(layers: &[Layer], path: &str) -> bool {
    let files: Vec<PathBuf> = shipping(layers, path).map(|(_, file)| file).collect();
    let Some((first, others)) = files.split_first().filter(|(_, others)| !others.is_empty()) else { return false };
    let first = std::fs::read(first).ok();
    others.iter().any(|file| std::fs::read(file).ok() != first)
}

pub fn path_of(file: &Path) -> Option<String> {
    let entry = super::modules::entry_of(super::folder().as_deref(), &file.to_string_lossy()).ok()?;
    (!Path::new(&entry).is_absolute()).then_some(entry)
}

pub fn of(path: &str) -> Home {
    home_in(linked_layers(), path)
}

pub fn contested(path: &str) -> bool {
    contested_in(linked_layers(), path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(files: &[(&str, &str)]) -> (tempfile::TempDir, Layer) {
        let dir = tempfile::tempdir().expect("layer");
        for (path, text) in files {
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
            std::fs::write(file, text).expect("file");
        }
        let layer = Layer::from(dir.path().to_path_buf());
        (dir, layer)
    }

    #[test]
    fn a_file_s_home_is_the_first_linked_folder_that_ships_it_and_two_different_ones_contest_it() {
        let (_one, one) = layer(&[("plugins/zz-a.ts", "1"), ("plugins/zz-same.ts", "s")]);
        let (_two, two) = layer(&[("plugins/zz-a.ts", "2"), ("plugins/zz-same.ts", "s"), ("tools/Zz.ts", "t")]);
        let layers = [one.clone(), two.clone()];
        assert_eq!(home_in(&layers, "plugins/zz-a.ts"), Home::Linked(one.root));
        assert_eq!(home_in(&layers, "tools/Zz.ts"), Home::Linked(two.root));
        assert_eq!(home_in(&layers, "tools/zz-nowhere.ts"), Home::Own);
        assert_eq!(home_in(&layers, "sdk/index.js"), Home::Platform);
        assert!(contested_in(&layers, "plugins/zz-a.ts"));
        assert!(!contested_in(&layers, "plugins/zz-same.ts"), "the same text is not a takeover");
        assert!(!contested_in(&layers, "tools/Zz.ts"));
    }
}
