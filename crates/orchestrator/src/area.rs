use std::path::{Component, Path, PathBuf};

use crate::places::names;
use crate::repos::Checkout;

pub fn enforced() -> bool {
    brand::tenants::several()
}

fn inner(data: &Path, folder: &Path) -> Option<PathBuf> {
    let real = data.canonicalize().ok()?;
    let inner = folder.strip_prefix(data).or_else(|_| folder.strip_prefix(&real)).ok()?;
    inner.components().all(|part| matches!(part, Component::Normal(_))).then(|| real.join(inner))
}

fn own_repository(folder: &Path) -> bool {
    match std::fs::symlink_metadata(folder.join(".git")) {
        Ok(found) => found.is_dir(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

pub fn holds(data: &Path, owner: &str, folder: &Path) -> bool {
    let Some(expected) = inner(data, folder) else { return false };
    let Some(area) = inner(data, &names::path(data, &names::area(owner))) else { return false };
    expected != area
        && expected.starts_with(&area)
        && folder.canonicalize().is_ok_and(|real| real == expected)
        && folder.is_dir()
        && own_repository(folder)
        && platform::confine::belongs_to(folder, Some(owner)).unwrap_or(false)
}

pub fn only_over(scheme: &str) {
    platform::git::only_over(scheme, workspaces::lazily);
}

pub fn allowed(data: &Path, owner: &str, folder: &Path) -> bool {
    !enforced() || holds(data, owner, folder)
}

pub fn elsewhere(owner: &str, id: &str, directory: &Path) -> bool {
    !directory.exists() && names::clone_of(directory, id).is_some_and(|name| name == names::workspace(owner, id))
}

pub(crate) fn kept_inside(data: &Path, owner: &str, mut checkout: Checkout) -> Checkout {
    if checkout.id.is_empty() || !enforced() {
        return checkout;
    }
    if checkout.directory.as_deref().is_some_and(|directory| !holds(data, owner, directory)) {
        let own = names::path(data, &names::workspace(owner, &checkout.id));
        checkout.directory = holds(data, owner, &own).then_some(own);
    }
    checkout
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_inside_the_own_area_is_allowed() {
        let base = tempfile::tempdir().expect("dir");
        let data = base.path();
        let own = data.join("workspaces/ana/r1");
        for folder in ["workspaces/ana/r1/src", "workspaces/bia/r1", "workspaces/ana/linked", "worktrees/w", "links"] {
            std::fs::create_dir_all(data.join(folder)).expect("dir");
        }
        std::os::unix::fs::symlink(data.join("workspaces/bia/r1"), data.join("workspaces/ana/out")).expect("link");
        std::fs::write(data.join("workspaces/ana/linked/.git"), "gitdir: ../../bia/r1/.git\n").expect("git");
        assert!(holds(data, "ana", &own));
        assert!(holds(data, "ana", &own.join("src")));
        assert!(holds(data, "ana", &data.canonicalize().expect("real").join("workspaces/ana/r1")));
        let bad = [
            "workspaces/ana", "workspaces", "workspaces/bia/r1", "workspaces/ana/out", "workspaces/ana/../bia/r1", "worktrees/w", "links", "",
            "workspaces/ana/missing", "workspaces/ana/linked",
        ];
        for folder in bad {
            assert!(!holds(data, "ana", &data.join(folder)), "{folder}");
        }
        assert!(!holds(data, "ana", Path::new("/etc")) && !holds(data, "ana", Path::new("workspaces/ana/r1")));
        assert!(!holds(data, "..", &data.join("workspaces/bia/r1")));
        assert!(allowed(data, "ana", Path::new("/etc")), "one person alone chooses any folder");
        assert!(elsewhere("ana", "r9", Path::new("/srv/two/workspaces/ana/r9")));
        assert!(!elsewhere("ana", "r9", Path::new("/srv/two/workspaces/bia/r9")));
        assert!(!elsewhere("ana", "r9", Path::new("/etc")));
    }

    #[test]
    fn with_several_people_a_checkout_outside_the_area_loses_its_folder() {
        brand::tenants::force(true);
        let base = tempfile::tempdir().expect("dir");
        let data = base.path();
        let checkout = |id: &str, directory: &Path| Checkout { id: id.into(), ..Checkout::scratch(directory) };
        let kept = |id: &str, directory: &Path| kept_inside(data, "ana", checkout(id, directory)).directory;
        assert_eq!(kept("r1", Path::new("/etc")), None);
        let own = data.join("workspaces/ana/r1");
        std::fs::create_dir_all(&own).expect("own");
        assert_eq!(kept("r1", Path::new("/etc")), Some(own.clone()));
        assert_eq!(kept("r1", &own), Some(own));
        assert_eq!(kept("", Path::new("/etc")), Some(PathBuf::from("/etc")), "a scratch folder is the program's own");
    }
}
