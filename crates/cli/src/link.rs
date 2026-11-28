use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[arg(help = "A folder shaped like the content folder (agents/, workflows/, connectors/...)")]
    folder: PathBuf,
}

pub fn run(args: Args) -> Result<ExitCode, String> {
    let home = content::home().ok_or("there is no content folder to link into")?;
    let linked = link(&args.folder, &home)?;
    for name in &linked {
        println!("linked {name} -> {}", args.folder.join(name).display());
    }
    Ok(ExitCode::SUCCESS)
}

pub fn link(source: &Path, home: &Path) -> Result<Vec<String>, String> {
    let source = source.canonicalize().map_err(|error| format!("{}: {error}", source.display()))?;
    std::fs::create_dir_all(home).map_err(|error| format!("{}: {error}", home.display()))?;
    let mut linked = Vec::new();
    for entry in std::fs::read_dir(&source).map_err(|error| format!("{}: {error}", source.display()))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        replace(&source.join(&name), &home.join(&name))?;
        linked.push(name);
    }
    linked.sort();
    Ok(linked)
}

fn replace(from: &Path, to: &Path) -> Result<(), String> {
    if let Ok(meta) = std::fs::symlink_metadata(to) {
        if !meta.file_type().is_symlink() {
            return Err(format!("{} is already there and is not a link; move it aside first", to.display()));
        }
        std::fs::remove_file(to).map_err(|error| format!("{}: {error}", to.display()))?;
    }
    std::os::unix::fs::symlink(from, to).map_err(|error| format!("{}: {error}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_top_level_entry_is_linked_and_a_real_file_is_never_replaced() {
        let base: PathBuf = std::env::temp_dir().join(format!("link-{}", std::process::id()));
        let (source, home) = (base.join("repo"), base.join("home"));
        std::fs::create_dir_all(source.join("agents")).expect("dir");
        std::fs::write(source.join("agents/developer.ts"), "x").expect("write");
        std::fs::write(source.join(".hidden"), "x").expect("write");
        assert_eq!(link(&source, &home).expect("link"), vec!["agents".to_owned()]);
        assert_eq!(std::fs::read_to_string(home.join("agents/developer.ts")).expect("read"), "x");
        assert!(link(&source, &home).is_ok(), "linking again replaces our own links");
        std::fs::write(home.join("keep.ts"), "mine").expect("write");
        std::fs::write(source.join("keep.ts"), "theirs").expect("write");
        assert!(link(&source, &home).is_err(), "a real file in the way is reported");
        let _ = std::fs::remove_dir_all(&base);
    }
}
