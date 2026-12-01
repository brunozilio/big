use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use objects::Key;
use sha2::{Digest, Sha256};
use store::fence::Claim;
use store::{Offer, Opening, Way, WorkPlace};
use workspaces::{Limits, Place, Problem};

use super::keep::{self, Unkept};
use super::names::{self, Note};
use super::repository::{self, retry};
use super::{aside, gone, linked};
use super::spec::{Make, Open, Spec};
use crate::agent::Failure;
use crate::git;
use crate::shared::Shared;

fn storing(error: &store::Error) -> Failure {
    retry(error.to_string())
}

fn lasting(problem: &Problem, text: String) -> Failure {
    if problem.lasting() { Failure::Blocked(text) } else { retry(text) }
}

fn refused(spec: &Spec, why: &str) -> Failure {
    Failure::Blocked(crate::texts::work_elsewhere(spec.language, &spec.name, why))
}

#[derive(Debug)]
pub enum Unopened {
    Wait(Failure),
    Offered(String, Way),
    Said(Failure),
}

impl From<Failure> for Unopened {
    fn from(failure: Failure) -> Unopened {
        Unopened::Said(failure)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Here,
    Fresh,
    Bring,
    Pristine,
    CatchUp,
}

fn reaches(shared: &Shared, spec: &Spec, row: &WorkPlace) -> bool {
    if row.owner == spec.owner || row.owner.is_empty() {
        return true;
    }
    let sees = |one: &str, other: &str| {
        shared.store.reach_of(one).is_ok_and(|keys| keys.iter().any(|key| key == other))
    };
    sees(&spec.owner, &row.owner) || sees(&row.owner, &spec.owner)
}

fn same_as_saved(shared: &Shared, spec: &Spec, row: &WorkPlace, note: Option<&Note>) -> bool {
    note.filter(|note| note.number == row.number && !note.bringing).is_some_and(|note| {
        keep::looked(shared, &spec.path).is_ok_and(|seen| seen.manifest.fingerprint == note.fingerprint)
    })
}

fn managed(shared: &Shared, spec: &Spec) -> bool {
    spec.path == names::path(&shared.config.data, &spec.name)
}

fn standing(shared: &Arc<Shared>, spec: &Spec, row: Option<&WorkPlace>, disk: &str) -> Result<Standing, Unopened> {
    let note = names::note(&shared.config.data, &spec.name);
    let there = spec.path.is_dir();
    if note.as_ref().is_some_and(|note| note.bringing) && there {
        discard(shared, spec)?;
    }
    let there = spec.path.is_dir();
    let Some(row) = row else { return Ok(if there { Standing::Here } else { Standing::Fresh }) };
    if !reaches(shared, spec, row) {
        return Err(Failure::Blocked(crate::texts::work_of_another(spec.language, &spec.name)).into());
    }
    if row.disk == disk && there {
        return Ok(Standing::Here);
    }
    gone::settled(shared, spec, row, disk)?;
    if row.number == 0 || row.work.accepted == Some(Way::Fresh) {
        return Ok(aside_if(shared, spec, there, note.as_ref())?);
    }
    if there && (same_as_saved(shared, spec, row, note.as_ref()) || (row.work.pristine && !managed(shared, spec))) {
        return Ok(Standing::Here);
    }
    let repository = there && matches!(spec.make, Make::Standing) && spec.path.join(".git").is_dir();
    if repository && (row.work.pristine || shared_by_others(&spec.path)) {
        own_aside(shared, spec, note.as_ref())?;
        if spec.path.is_dir() {
            return Ok(Standing::CatchUp);
        }
    } else if there {
        aside_if(shared, spec, there, note.as_ref())?;
    }
    Ok(if row.work.pristine && row.work.object.is_none() { Standing::Pristine } else { Standing::Bring })
}

fn shared_by_others(folder: &Path) -> bool {
    folder.join(".git").is_dir() && git::run(folder, &["worktree", "list", "--porcelain"])
        .is_some_and(|listed| listed.lines().filter(|line| line.starts_with("worktree ")).count() > 1)
}

fn own_aside(shared: &Arc<Shared>, spec: &Spec, note: Option<&Note>) -> Result<(), Failure> {
    let seen = keep::looked(shared, &spec.path);
    let nothing = seen.is_ok_and(|seen| {
        seen.pristine() || note.is_some_and(|note| !note.bringing && note.fingerprint == seen.manifest.fingerprint)
    });
    if nothing {
        return Ok(());
    }
    match aside::put(shared, &spec.name, &spec.path) {
        Ok(()) => Ok(()),
        Err(Unkept::Lasting(why)) if managed(shared, spec) && !shared_by_others(&spec.path) => {
            aside::parked(shared, &spec.name, &spec.path, &why).map_err(|why| refused(spec, &why))
        }
        Err(Unkept::Lasting(why)) => Err(refused(spec, &why)),
        Err(Unkept::Now(why)) => Err(retry(why)),
        Err(Unkept::Overtaken) => Err(retry(spec.name.clone())),
    }
}

fn aside_if(shared: &Arc<Shared>, spec: &Spec, there: bool, note: Option<&Note>) -> Result<Standing, Failure> {
    if there {
        own_aside(shared, spec, note)?;
        discard(shared, spec)?;
    }
    Ok(Standing::Fresh)
}

pub fn discard(shared: &Shared, spec: &Spec) -> Result<(), Failure> {
    removed(&spec.path).map_err(|error| retry(error.to_string()))?;
    names::forget_note(&shared.config.data, &spec.name);
    Ok(())
}

pub fn removed(folder: &Path) -> std::io::Result<()> {
    let linked = folder.join(".git").is_file();
    let repository = linked.then(|| git::run(folder, &["rev-parse", "--path-format=absolute", "--git-common-dir"])).flatten();
    if let Some(repository) = repository.as_deref().map(Path::new).and_then(Path::parent) {
        let place = folder.to_string_lossy().into_owned();
        let _ = git::attempt(repository, &["worktree", "remove", "--force", "--force", &place]);
    }
    if folder.exists() {
        std::fs::remove_dir_all(folder)?;
    }
    Ok(())
}

fn fetched(shared: &Shared, spec: &Spec, row: &WorkPlace) -> Result<tempfile::NamedTempFile, Unopened> {
    let named = row.work.object.as_deref().unwrap_or_default();
    let key = Key::new(named).map_err(|error| retry(error.to_string()))?;
    let room = names::room(&shared.config.data);
    platform::confine::passable_dir(&room).map_err(|error| retry(error.to_string()))?;
    let file = tempfile::NamedTempFile::new_in(&room).map_err(|error| retry(error.to_string()))?;
    match shared.config.objects.now().fetch(&key, file.path()) {
        Ok(true) => {}
        Ok(false) => return Err(Unopened::Offered(crate::texts::save_missing(spec.language).to_owned(), Way::Fresh)),
        Err(error) => return Err(retry(error.to_string()).into()),
    }
    let mut digest = Sha256::new();
    let mut source = std::fs::File::open(file.path()).map_err(|error| retry(error.to_string()))?;
    let mut buffer = vec![0_u8; 256 * 1024];
    let mut size = 0;
    loop {
        let read = source.read(&mut buffer).map_err(|error| retry(error.to_string()))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        digest.update(&buffer[..read]);
    }
    if size != row.work.size || format!("{:x}", digest.finalize()) != row.work.sha256 {
        return Err(Unopened::Offered(crate::texts::save_broken(spec.language).to_owned(), Way::Fresh));
    }
    Ok(file)
}

fn repository_for(shared: &Arc<Shared>, spec: &Spec, row: &WorkPlace, file: &Path) -> Result<Option<std::path::PathBuf>, Failure> {
    if let Make::Tree { repository: Some(folder), .. } = &spec.make
        && workspaces::is_repository(folder)
    {
        return Ok(Some(folder.clone()));
    }
    let found;
    let kept = match &row.work.repository {
        Some(kept) => kept,
        None => {
            let manifest = workspaces::manifest(file).map_err(|problem| lasting(&problem, problem.to_string()))?;
            let root = manifest.parts.first().filter(|part| part.path.is_empty() && part.kind == workspaces::Kind::Linked);
            let Some(remote) = root.and_then(|part| part.remote.as_deref()) else { return Ok(None) };
            found = linked::from_remote(shared, remote, &spec.owner);
            &found
        }
    };
    if kept.place.as_deref() == Some(spec.name.as_str()) {
        return Ok(None);
    }
    repository::again(shared, kept).map(Some)
}

fn made_room(shared: &Shared, spec: &Spec) -> Result<(), Failure> {
    let data = &shared.config.data;
    let parent = spec.path.parent().unwrap_or(data);
    let made = if spec.name.starts_with(names::WORKTREES) {
        platform::confine::shared_dir(parent)
    } else if spec.name.starts_with(names::WORKSPACES) {
        platform::confine::dir_for(parent, Some(&spec.owner))
    } else {
        platform::confine::passable_dir(parent)
    };
    made.map_err(|error| retry(error.to_string()))
}

fn bring(shared: &Arc<Shared>, spec: &Spec, row: &WorkPlace) -> Result<(), Unopened> {
    let file = fetched(shared, spec, row)?;
    let repository = repository_for(shared, spec, row, file.path())?;
    let data = &shared.config.data;
    let bringing = Note { place: spec.name.clone(), bringing: true, ..Note::default() };
    names::keep_note(data, &bringing).map_err(|error| retry(error.to_string()))?;
    made_room(shared, spec)?;
    let secret = keep::secret(shared);
    let settings = &shared.config.places;
    let limits = Limits { bytes: settings.bytes, files: settings.files, secret: &secret, others: &keep::others };
    let room = names::room(data);
    let helper = spec.repository.as_ref().or(row.work.repository.as_ref());
    let helper = helper.map(|kept| repository::credentials(shared, &kept.owner, &serde_json::Value::Null, &kept.id));
    let place = Place {
        folder: &spec.path,
        repository: repository.as_deref(),
        room: &room,
        owner: &spec.owner,
        helper: helper.as_deref().unwrap_or_default(),
    };
    let restored = match workspaces::restore(file.path(), &place, &limits) {
        Ok(restored) => restored,
        Err(problem) => {
            discard(shared, spec)?;
            let told = crate::texts::not_restored(spec.language, &spec.name, &problem.to_string());
            let offered = problem.lasting();
            return Err(if offered { Unopened::Offered(told, Way::Fresh) } else { retry(told).into() });
        }
    };
    let note = Note {
        place: spec.name.clone(),
        number: row.number,
        fingerprint: restored.fingerprint,
        bringing: false,
        brought: true,
        aside: false,
    };
    tracing::info!(place = spec.name, number = row.number, "the work in a folder was brought to this server");
    Ok(names::keep_note(data, &note).map_err(|error| retry(error.to_string()))?)
}

fn caught_up(shared: &Shared, spec: &Spec, row: &WorkPlace) -> Result<(), Unopened> {
    let over = managed(shared, spec);
    let problem = if row.work.object.is_none() {
        workspaces::clear(&spec.path)
    } else {
        let file = fetched(shared, spec, row)?;
        workspaces::catch_up(file.path(), &spec.path, &names::room(&shared.config.data), over)
    };
    problem.map_err(|problem| {
        let told = crate::texts::not_restored(spec.language, &spec.name, &problem.to_string());
        lasting(&problem, told)
    })?;
    let fingerprint = keep::looked(shared, &spec.path).map(|seen| seen.manifest.fingerprint).unwrap_or_default();
    let note = Note { place: spec.name.clone(), number: row.number, fingerprint, ..Note::default() };
    Ok(names::keep_note(&shared.config.data, &note).map_err(|error| retry(error.to_string()))?)
}

fn caught_up_or_brought(shared: &Arc<Shared>, spec: &Spec, row: &WorkPlace) -> Result<(), Unopened> {
    let tried = caught_up(shared, spec, row);
    let whole = row.work.object.is_some() && managed(shared, spec) && !shared_by_others(&spec.path);
    match tried {
        Err(Unopened::Said(failure)) if whole => {
            tracing::warn!(place = spec.name, ?failure, "a repository could not catch up and is brought whole");
            discard(shared, spec)?;
            bring(shared, spec, row)
        }
        done => done,
    }
}

fn again(shared: &Arc<Shared>, spec: &Spec, row: &WorkPlace) -> Result<(), Unopened> {
    let found = row.work.repository.clone().or_else(|| linked::by_place(shared, &spec.name));
    let kept = found.filter(|kept| kept.remote.is_some());
    let kept = kept.ok_or_else(|| refused(spec, crate::texts::never_saved(spec.language)))?;
    repository::again(shared, &kept)?;
    Ok(())
}

fn started_over(shared: &Arc<Shared>, spec: &Spec, row: &WorkPlace) -> Result<(), Unopened> {
    if !aside::own(&spec.name) {
        return again(shared, spec, row);
    }
    let folder = spec.name.rsplit('/').next().unwrap_or_default();
    if let Some(kept) = row.work.repository.as_ref().filter(|_| spec.name.starts_with(names::WORKTREES)) {
        let repository = repository::again(shared, kept)?;
        let branch = kept.branch.clone().unwrap_or_else(|| folder.to_owned());
        let made = git::worktree(Some(&repository), &shared.config.data, &branch, None, folder, &spec.owner);
        made.map_err(|error| crate::agent::unmade(&kept.id, &error))?;
        return Ok(());
    }
    made_room(shared, spec)?;
    let made = platform::confine::dir_for(&spec.path, Some(&spec.owner));
    Ok(made.map_err(|error| retry(error.to_string()))?)
}

fn fresh(shared: &Arc<Shared>, spec: &Spec, row: Option<&WorkPlace>) -> Result<(), Unopened> {
    let accepted = row.is_some_and(|row| row.work.accepted == Some(Way::Fresh));
    match &spec.make {
        Make::Standing if spec.path.is_dir() => Ok(()),
        Make::Standing => match row {
            Some(row) if accepted => started_over(shared, spec, row),
            Some(_) => Err(Unopened::Offered(crate::texts::never_saved(spec.language).to_owned(), Way::Fresh)),
            None => Err(refused(spec, crate::texts::never_saved(spec.language)).into()),
        },
        Make::Scratch => Ok(platform::confine::dir_for(&spec.path, Some(&spec.owner))
            .map_err(|error| Failure::permanent(error.to_string()))?),
        Make::Tree { repository, branch, base, expected } => {
            let folder = spec.name.rsplit('/').next().unwrap_or_default();
            let data = &shared.config.data;
            let made = git::worktree(repository.as_deref(), data, branch, base.as_deref(), folder, &spec.owner);
            let path = made.map_err(|error| crate::agent::unmade(spec.repository.as_ref().map_or("", |kept| &kept.id), &error))?;
            match expected {
                Some(commit) if !accepted && !git::contains(&path, commit) => {
                    removed(&path).map_err(|error| retry(error.to_string()))?;
                    let why = crate::texts::commit_missing(spec.language, commit);
                    Err(match row {
                        Some(_) => Unopened::Offered(why, Way::Fresh),
                        None => refused(spec, &why).into(),
                    })
                }
                _ => Ok(()),
            }
        }
    }
}

fn placed(shared: &Arc<Shared>, spec: &Spec, known: Option<&WorkPlace>, disk: &str) -> Result<(), Unopened> {
    match (standing(shared, spec, known, disk)?, known) {
        (Standing::Bring, Some(row)) => bring(shared, spec, row),
        (Standing::Pristine, Some(row)) => again(shared, spec, row),
        (Standing::CatchUp, Some(row)) => caught_up_or_brought(shared, spec, row),
        (Standing::Here, _) => Ok(()),
        _ => fresh(shared, spec, known),
    }
}

fn offered(shared: &Shared, spec: &Spec, row: Option<&WorkPlace>, claim: &Claim, refusal: Unopened) -> Unopened {
    let Unopened::Offered(why, way) = refusal else { return refusal };
    let next = match way {
        Way::Last => crate::texts::way_last(spec.language, row.and_then(gone::since)),
        Way::Fresh => crate::texts::way_fresh(spec.language).to_owned(),
    };
    let said = format!("{}; {next}", crate::texts::work_elsewhere(spec.language, &spec.name, &why));
    match shared.store.offer_work(claim, &spec.name, &Offer { said: said.clone(), way }) {
        Ok(()) => Unopened::Said(Failure::Blocked(said)),
        Err(error) => Unopened::Said(storing(&error)),
    }
}

pub fn open(shared: &Arc<Shared>, spec: &Spec, claim: Claim) -> Result<Open, Unopened> {
    let disk = names::disk(&shared.config.data).map_err(|error| retry(error.to_string()))?;
    let known = shared.store.work_place(&spec.name).map_err(|error| storing(&error))?;
    if spec.name.starts_with(names::SCRATCH) {
        let parent = shared.config.data.join(names::SCRATCH);
        platform::confine::passable_dir(&parent).map_err(|error| retry(error.to_string()))?;
    }
    let lost = known.as_ref().and_then(|row| gone::lost(spec, row, &disk, spec.path.is_dir()));
    placed(shared, spec, known.as_ref(), &disk)
        .map_err(|refusal| offered(shared, spec, known.as_ref(), &claim, refusal))?;
    let root = shared.config.data.to_string_lossy().into_owned();
    let opening = Opening {
        place: &spec.name,
        owner: &spec.owner,
        item: &spec.item,
        disk: &disk,
        root: &root,
        repository: spec.repository.as_ref(),
        lost: lost.as_ref(),
    };
    let row = shared.store.open_work_place(&claim, &opening).map_err(|error| storing(&error))?;
    let brought = names::note(&shared.config.data, &spec.name).is_some_and(|note| note.brought);
    Ok(Open { claim, row, path: spec.path.clone(), users: 0, brought })
}

pub fn reset(shared: &Shared, open: &mut Open) -> Result<(), Failure> {
    let known = shared.store.work_place(&open.row.place).map_err(|error| storing(&error))?;
    let Some(commit) = known.and_then(|row| row.work.reset) else { return Ok(()) };
    if !git::restore(&open.path, &commit) {
        return Err(retry(format!("{} could not go back to {commit}", open.row.place)));
    }
    shared.store.reset_done(&open.row.place, &commit).map_err(|error| storing(&error))?;
    open.row.work.reset = None;
    Ok(())
}
