use std::path::{Path, PathBuf};

use orchestrator::{Sealed, places::names};

const INSTALLED: &str = "sdks";
const HTTPS: &str = "https";

fn named() -> Vec<PathBuf> {
    let written = [
        brand::secrets::KEY_FILE.get(),
        brand::secrets::PREVIOUS_KEY_FILE.get(),
        brand::browser::LOGIC_KEY_FILE.get(),
        brand::database::URL_FILE.get(),
        brand::database::PASSWORD_SECRET_FILE.get(),
        brand::auth::SETUP_FILE.get(),
    ];
    let files = written.into_iter().map(str::trim).filter(|file| !file.is_empty()).map(PathBuf::from);
    files.chain(orchestrator::config_files()).collect()
}

fn sealed(data: &Path) -> Sealed {
    let open = [crate::LINKS_FOLDER, INSTALLED, brand::browser::FILES_FOLDER.get()].map(|name| data.join(name));
    let shared = [names::WORKSPACES, names::WORKTREES, names::SCRATCH].map(|name| data.join(name));
    Sealed {
        data: data.to_path_buf(),
        open: open.into_iter().chain(platform::confine::homes()).collect(),
        files: named(),
        shared: shared.into(),
        area: |data, owner| names::path(data, &names::area(owner)),
    }
}

pub fn guard(data: &Path) {
    if !crate::scope::shared_mode() {
        return;
    }
    orchestrator::area::only_over(HTTPS);
    orchestrator::seal(sealed(data));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_work_in_stays_open_and_the_rest_of_the_data_does_not() {
        let data = Path::new("/data");
        let sealed = sealed(data);
        assert_eq!(sealed.data, data);
        for open in ["links", "sdks"] {
            assert!(sealed.open.contains(&data.join(open)), "{open}");
        }
        assert_eq!(sealed.shared, ["workspaces", "worktrees", "scratch"].map(|name| data.join(name)));
        assert_eq!((sealed.area)(data, "ana"), data.join("workspaces/ana"));
        assert!(!sealed.open.iter().any(|open| data.starts_with(open)));
        assert!(!sealed.files.is_empty(), "the configuration holds secrets too");
    }
}
