use std::path::{Path, PathBuf};

use store::KeptRepository;

use super::{names, repository};
use crate::area;
use crate::git;
use crate::shared::Shared;

fn of_folder(folder: &Path) -> Option<PathBuf> {
    if !folder.join(".git").is_file() {
        return None;
    }
    let common = git::run(folder, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    Path::new(&common).parent().map(Path::to_path_buf)
}

fn same_folder(one: &Path, other: &Path) -> bool {
    one == other || matches!((one.canonicalize(), other.canonicalize()), (Ok(one), Ok(other)) if one == other)
}

fn declared(shared: &Shared, wanted: impl Fn(&KeptRepository, &Path) -> bool) -> Option<KeptRepository> {
    for application in shared.store.applications().ok()? {
        let Ok(value) = serde_json::to_value(&application) else { continue };
        let input = serde_json::json!({ "application": value });
        let owner = repository::owner(shared, &input);
        for checkout in repository::located(shared, &input, crate::repos::of_input(&input, None)) {
            let (Some(place), Some(directory)) = (repository::name_of(&checkout, &owner), checkout.directory.as_deref())
            else {
                continue;
            };
            let source = shared.store.repository_source(&owner, &checkout.id).ok().flatten();
            let kept = KeptRepository {
                id: checkout.id.clone(),
                owner: owner.clone(),
                place: Some(place),
                remote: source.map(|source| source.remote).filter(|remote| !remote.is_empty()),
                name: checkout.name.clone(),
                branch: None,
            };
            if wanted(&kept, directory) {
                return Some(kept);
            }
        }
    }
    None
}

fn managed(name: &str) -> Option<(String, String)> {
    let mut parts = name.strip_prefix(names::WORKSPACES)?.trim_start_matches('/').split('/');
    Some((parts.next()?.to_owned(), parts.next()?.to_owned()))
}

struct Reach(Option<Vec<String>>);

impl Reach {
    fn of(shared: &Shared, owner: &str) -> Reach {
        Reach(area::enforced().then(|| shared.store.reach_of(owner).unwrap_or_else(|_| vec![owner.to_owned()])))
    }

    fn allows(&self, owner: &str) -> bool {
        self.0.as_ref().is_none_or(|reach| reach.iter().any(|known| known == owner))
    }

    fn holds(&self, data: &Path, folder: &Path) -> bool {
        self.0.as_ref().is_none_or(|reach| reach.iter().any(|owner| area::holds(data, owner, folder)))
    }
}

pub fn by_place(shared: &Shared, place: &str) -> Option<KeptRepository> {
    declared(shared, |kept, _| kept.place.as_deref() == Some(place))
}

fn holding(shared: &Shared, folder: &Path) -> Option<PathBuf> {
    let itself = folder.join(".git").is_dir()
        && names::named(&shared.config.data, folder).is_some_and(|name| name.starts_with(names::WORKSPACES));
    if itself { Some(folder.to_path_buf()) } else { of_folder(folder) }
}

pub fn repository_of(shared: &Shared, folder: &Path, owner: &str) -> Option<KeptRepository> {
    let reach = Reach::of(shared, owner);
    let repository = holding(shared, folder).filter(|repository| reach.holds(&shared.config.data, repository))?;
    let remote = git::origin(&repository).map(|url| workspaces::without_secrets(&url));
    let branch = git::run(folder, &["branch", "--show-current"]).filter(|branch| !branch.is_empty());
    let place = names::named(&shared.config.data, &repository);
    let kept = declared(shared, |kept, directory| {
        reach.allows(&kept.owner) && (same_folder(directory, &repository) || (place.is_some() && kept.place == place))
    });
    let kept = kept.or_else(|| {
        let (owner, id) = managed(place.as_deref()?)?;
        Some(KeptRepository { name: id.clone(), id, owner, place, ..KeptRepository::default() })
    });
    let kept = kept.unwrap_or_else(|| {
        let name = repository.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let id = names::digest(remote.as_deref().unwrap_or(&repository.to_string_lossy()));
        KeptRepository { id, owner: owner.to_owned(), name, ..KeptRepository::default() }
    });
    Some(KeptRepository { remote, branch, ..kept })
}

pub fn from_remote(shared: &Shared, remote: &str, owner: &str) -> KeptRepository {
    let reach = Reach::of(shared, owner);
    let known = declared(shared, |kept, _| {
        reach.allows(&kept.owner) && kept.remote.as_deref().is_some_and(|known| workspaces::same(known, remote))
    });
    known.unwrap_or_else(|| KeptRepository {
        id: names::digest(remote),
        owner: owner.to_owned(),
        remote: Some(remote.to_owned()),
        name: remote.to_owned(),
        ..KeptRepository::default()
    })
}
