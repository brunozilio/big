use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub const FOLDER: &str = "links";

#[derive(Debug, clap::Args)]
pub struct Args {
    #[arg(
        help = "A folder shaped like the content folder (agents/, workflows/, connectors/...); none lists the links"
    )]
    folder: Option<PathBuf>,
    #[arg(long, help = "Remove the link with this name")]
    remove: Option<String>,
}

pub fn run(args: Args) -> Result<ExitCode, String> {
    let links = crate::data_dir()?.join(FOLDER);
    match (args.folder, args.remove) {
        (_, Some(name)) => {
            remove(&links, &name)?;
            println!("removed the link {name}");
        }
        (Some(folder), None) => {
            let name = add(&links, &folder)?;
            println!("linked {name} -> {}; restart to load it", folder.display());
        }
        (None, None) => {
            for root in content::linked_roots(&links) {
                println!("{}", root.display());
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn load(data: &Path) {
    let _ = content::use_links(content::linked_roots(&data.join(FOLDER)));
}

pub fn add(links: &Path, folder: &Path) -> Result<String, String> {
    let source = folder.canonicalize().map_err(|error| format!("{}: {error}", folder.display()))?;
    if !source.is_dir() {
        return Err(format!("{} is not a folder", source.display()));
    }
    let name = source.file_name().map(|name| name.to_string_lossy().into_owned()).ok_or("the folder has no name")?;
    std::fs::create_dir_all(links).map_err(|error| format!("{}: {error}", links.display()))?;
    let target = links.join(&name);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if !meta.file_type().is_symlink() {
            return Err(format!("{} is already there and is not a link", target.display()));
        }
        std::fs::remove_file(&target).map_err(|error| format!("{}: {error}", target.display()))?;
    }
    std::os::unix::fs::symlink(&source, &target).map_err(|error| format!("{}: {error}", target.display()))?;
    Ok(name)
}

pub fn remove(links: &Path, name: &str) -> Result<(), String> {
    let target = links.join(name);
    let is_link = std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_symlink());
    if !is_link {
        return Err(format!("there is no link named {name}"));
    }
    std::fs::remove_file(&target).map_err(|error| format!("{}: {error}", target.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_linked_by_its_name_listed_relinked_and_removed() {
        let base = tempfile::tempdir().expect("folder");
        let repo = base.path().join("dev-flow");
        std::fs::create_dir_all(repo.join("agents")).expect("dir");
        let links = base.path().join(FOLDER);
        assert_eq!(add(&links, &repo).expect("link"), "dev-flow");
        assert_eq!(content::linked_roots(&links), vec![repo.canonicalize().expect("canonical")]);
        assert_eq!(add(&links, &repo).expect("again"), "dev-flow", "linking again replaces the link");
        std::fs::write(links.join("kept"), "x").expect("write");
        assert_eq!(content::linked_roots(&links).len(), 1, "a plain file is not a linked folder");
        remove(&links, "dev-flow").expect("remove");
        assert!(content::linked_roots(&links).is_empty());
        assert!(remove(&links, "kept").is_err(), "only links are removed");
    }
}
