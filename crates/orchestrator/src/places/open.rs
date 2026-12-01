use std::io::Read as _;
use std::path::Path;

use objects::Key;
use sha2::{Digest, Sha256};
use store::fence::Claim;
use store::{Opening, WorkPlace};
use workspaces::{Limits, Place, Problem};

use super::keep::{self, Unkept};
use super::names::{self, Note};
use super::repository::{self, retry};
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

#[derive(Debug, PartialEq, Eq)]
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

fn standing(shared: &Shared, spec: &Spec, row: Option<&WorkPlace>, disk: &str) -> Result<Standing, Failure> {
    let note = names::note(&shared.config.data, &spec.name);
    let there = spec.path.is_dir();
    if note.as_ref().is_some_and(|note| note.bringing) && there {
        discard(shared, spec)?;
    }
    let there = spec.path.is_dir();
    let Some(row) = row else { return Ok(if there { Standing::Here } else { Standing::Fresh }) };
    if !reaches(shared, spec, row) {
        return Err(Failure::Blocked(crate::texts::work_of_another(spec.language, &spec.name)));
    }
    if row.disk == disk && there {
        return Ok(Standing::Here);
    }
    if let Some(why) = &row.work.unsaved {
        return Err(refused(spec, why));
    }
    if row.number == 0 {
        return Ok(if there && row.disk == disk { Standing::Here } else { aside_if(shared, spec, there, note.as_ref())? });
    }
    if there && same_as_saved(shared, spec, row, note.as_ref()) {
        return Ok(Standing::Here);
    }
    if there && row.work.pristine {
        return Ok(Standing::Here);
    }
    if there && matches!(spec.make, Make::Standing) && linked(&spec.path) {
        return Ok(Standing::CatchUp);
    }
    if there {
        aside_if(shared, spec, there, note.as_ref())?;
    }
    Ok(if row.work.pristine { Standing::Pristine } else { Standing::Bring })
}

fn linked(folder: &Path) -> bool {
    folder.join(".git").is_dir() && git::run(folder, &["worktree", "list", "--porcelain"])
        .is_some_and(|listed| listed.lines().filter(|line| line.starts_with("worktree ")).count() > 1)
}

fn aside_if(shared: &Shared, spec: &Spec, there: bool, note: Option<&Note>) -> Result<Standing, Failure> {
    if there {
        let known = note.map(|note| note.fingerprint.clone()).unwrap_or_default();
        let same = keep::looked(shared, &spec.path).is_ok_and(|seen| seen.manifest.fingerprint == known);
        if !same {
            keep::set_aside(shared, &spec.name, &spec.path).map_err(|unkept| match unkept {
                Unkept::Lasting(why) => refused(spec, &why),
                Unkept::Now(why) => retry(why),
                Unkept::Overtaken => retry(spec.name.clone()),
            })?;
        }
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

fn fetched(shared: &Shared, spec: &Spec, row: &WorkPlace) -> Result<tempfile::NamedTempFile, Failure> {
    let named = row.work.object.as_deref().unwrap_or_default();
    let key = Key::new(named).map_err(|error| retry(error.to_string()))?;
    let room = names::room(&shared.config.data);
    platform::confine::passable_dir(&room).map_err(|error| retry(error.to_string()))?;
    let file = tempfile::NamedTempFile::new_in(&room).map_err(|error| retry(error.to_string()))?;
    match shared.config.objects.now().fetch(&key, file.path()) {
        Ok(true) => {}
        Ok(false) => return Err(refused(spec, crate::texts::save_missing(spec.language))),
        Err(error) => return Err(retry(error.to_string())),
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
        return Err(refused(spec, crate::texts::save_broken(spec.language)));
    }
    Ok(file)
}

fn bring(shared: &Shared, spec: &Spec, row: &WorkPlace) -> Result<(), Failure> {
    let file = fetched(shared, spec, row)?;
    let repository = match (&spec.make, &row.work.repository) {
        (Make::Tree { repository: Some(folder), .. }, _) if workspaces::is_repository(folder) => Some(folder.clone()),
        (_, Some(kept)) if kept.place.as_deref() != Some(spec.name.as_str()) => Some(repository::again(shared, kept)?),
        _ => None,
    };
    let data = &shared.config.data;
    let bringing = Note { place: spec.name.clone(), bringing: true, ..Note::default() };
    names::keep_note(data, &bringing).map_err(|error| retry(error.to_string()))?;
    let parent = spec.path.parent().unwrap_or(data);
    let made = if spec.name.starts_with(names::WORKTREES) {
        platform::confine::shared_dir(parent)
    } else if spec.name.starts_with(names::WORKSPACES) {
        platform::confine::dir_for(parent, Some(&spec.owner))
    } else {
        platform::confine::passable_dir(parent)
    };
    made.map_err(|error| retry(error.to_string()))?;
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
            return Err(lasting(&problem, told));
        }
    };
    let note = Note {
        place: spec.name.clone(),
        number: row.number,
        fingerprint: restored.fingerprint,
        bringing: false,
        brought: true,
    };
    tracing::info!(place = spec.name, number = row.number, "the work in a folder was brought to this server");
    names::keep_note(data, &note).map_err(|error| retry(error.to_string()))
}

fn caught_up(shared: &Shared, spec: &Spec, row: &WorkPlace) -> Result<(), Failure> {
    let file = fetched(shared, spec, row)?;
    let room = names::room(&shared.config.data);
    workspaces::catch_up(file.path(), &spec.path, &room).map_err(|problem| {
        let told = crate::texts::not_restored(spec.language, &spec.name, &problem.to_string());
        lasting(&problem, told)
    })?;
    let note = Note { place: spec.name.clone(), number: row.number, ..Note::default() };
    names::keep_note(&shared.config.data, &note).map_err(|error| retry(error.to_string()))
}

fn fresh(shared: &Shared, spec: &Spec) -> Result<(), Failure> {
    match &spec.make {
        Make::Standing if spec.path.is_dir() => Ok(()),
        Make::Standing => Err(refused(spec, crate::texts::never_saved(spec.language))),
        Make::Scratch => platform::confine::dir_for(&spec.path, Some(&spec.owner))
            .map_err(|error| Failure::permanent(error.to_string())),
        Make::Tree { repository, branch, base, expected } => {
            let folder = spec.name.rsplit('/').next().unwrap_or_default();
            let data = &shared.config.data;
            let made = git::worktree(repository.as_deref(), data, branch, base.as_deref(), folder, &spec.owner);
            let path = made.map_err(|error| crate::agent::unmade(spec.repository.as_ref().map_or("", |kept| &kept.id), &error))?;
            match expected {
                Some(commit) if !git::contains(&path, commit) => {
                    removed(&path).map_err(|error| retry(error.to_string()))?;
                    Err(refused(spec, crate::texts::commit_missing(spec.language, commit).as_str()))
                }
                _ => Ok(()),
            }
        }
    }
}

pub fn open(shared: &Shared, spec: &Spec, claim: Claim) -> Result<Open, Failure> {
    let disk = names::disk(&shared.config.data).map_err(|error| retry(error.to_string()))?;
    let known = shared.store.work_place(&spec.name).map_err(|error| storing(&error))?;
    if spec.name.starts_with(names::SCRATCH) {
        let parent = shared.config.data.join(names::SCRATCH);
        platform::confine::passable_dir(&parent).map_err(|error| retry(error.to_string()))?;
    }
    let standing = standing(shared, spec, known.as_ref(), &disk)?;
    match (&standing, &known) {
        (Standing::Bring, Some(row)) => bring(shared, spec, row)?,
        (Standing::Pristine, Some(row)) => {
            let kept = row.work.repository.as_ref().ok_or_else(|| refused(spec, crate::texts::never_saved(spec.language)))?;
            repository::again(shared, kept)?;
        }
        (Standing::CatchUp, Some(row)) => caught_up(shared, spec, row)?,
        (Standing::Here, _) => {}
        _ => fresh(shared, spec)?,
    }
    let root = shared.config.data.to_string_lossy().into_owned();
    let opening = Opening {
        place: &spec.name,
        owner: &spec.owner,
        item: &spec.item,
        disk: &disk,
        root: &root,
        repository: spec.repository.as_ref(),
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
    shared.store.ask_reset(&open.row.place, None).map_err(|error| storing(&error))?;
    open.row.work.reset = None;
    Ok(())
}
