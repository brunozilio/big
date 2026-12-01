use std::io::Seek as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use objects::{Key, Put};
use store::fence::Claim;
use store::{KeptWork, WorkPlace};
use workspaces::{Limits, Problem, Seen};

use super::names::{self, Note, SPACE, SUPERSEDED};
use super::spec::Open;
use crate::shared::Shared;

const TRIES: u32 = 3;
const AGAIN: Duration = Duration::from_millis(700);
const MEDIA: &str = "application/octet-stream";
const SHOWN: usize = 40;

#[derive(Debug)]
pub enum Unkept {
    Lasting(String),
    Now(String),
    Overtaken,
}

impl Unkept {
    fn of(problem: &Problem) -> Unkept {
        if problem.lasting() { Unkept::Lasting(problem.to_string()) } else { Unkept::Now(problem.to_string()) }
    }
}

pub fn secret(shared: &Shared) -> impl Fn(&Path) -> bool + Send + Sync + use<> {
    let floor = Arc::clone(shared.places.floor.get_or_init(|| Arc::new(agent_engine::policy_gate::floor())));
    move |path: &Path| floor.holds_secrets(path)
}

pub fn others(name: &str) -> bool {
    name.starts_with(concat!(brand::command!(), "/"))
}

pub fn looked(shared: &Shared, folder: &Path) -> workspaces::Result<Seen> {
    let secret = secret(shared);
    let settings = &shared.config.places;
    let limits = Limits { bytes: settings.bytes, files: settings.files, secret: &secret, others: &others };
    workspaces::seen(folder, &names::room(&shared.config.data), &limits)
}

fn key(place: &str, name: &str) -> objects::Result<Key> {
    Key::of(SPACE, &[&names::digest(place), name])
}

struct Sent {
    key: Key,
    sha256: String,
    size: u64,
}

fn sent(shared: &Shared, seen: Seen, key: Key) -> Result<Sent, Unkept> {
    let room = names::room(&shared.config.data);
    let kept = workspaces::save(seen, &room, shared.config.places.bytes).map_err(|problem| Unkept::of(&problem))?;
    let objects = &shared.config.objects;
    let failed = |error: objects::Failure| Unkept::Now(error.to_string());
    let mut last = Unkept::Overtaken;
    let tries = if shared.token.is_cancelled() { 2 } else { TRIES };
    for tried in 0..tries {
        if tried > 0 {
            std::thread::sleep(AGAIN * tried * tried);
        }
        let mut file = kept.file.reopen().map_err(|error| Unkept::Now(error.to_string()))?;
        file.rewind().map_err(|error| Unkept::Now(error.to_string()))?;
        let mut spool = objects.spool().map_err(failed)?;
        if !spool.copy(&mut file, kept.size).map_err(failed)? {
            return Err(Unkept::Now("what was saved grew while it was sent".into()));
        }
        let spooled = spool.finish().map_err(failed)?;
        let (sha256, size) = (spooled.sha256().to_owned(), spooled.size());
        match objects.now().put(&key, spooled, Put::of(MEDIA)) {
            Ok(_) => return Ok(Sent { key, sha256, size }),
            Err(error) => last = failed(error),
        }
    }
    Err(last)
}

fn shown(seen: &Seen) -> Vec<String> {
    let excluded = seen.manifest.excluded();
    let mut names: Vec<String> = excluded.secret.iter().chain(&excluded.ignored).take(SHOWN).cloned().collect();
    let more = (excluded.secret.len() + excluded.ignored.len() + excluded.more).saturating_sub(names.len());
    if more > 0 {
        names.push(format!("+{more}"));
    }
    names
}

fn committed(shared: &Shared, open: &mut Open, work: &KeptWork) -> Result<Option<WorkPlace>, Unkept> {
    let failed = |error: store::Error| Unkept::Now(error.to_string());
    for _ in 0..2 {
        match shared.store.keep_work(&open.claim, &open.row, work) {
            Ok(Some(row)) => return Ok(Some(row)),
            Ok(None) => {
                let known = shared.store.work_place(&open.row.place).map_err(failed)?;
                match known.filter(|known| known.epoch == open.row.epoch && known.number > open.row.number) {
                    Some(known) => open.row = known,
                    None => return Ok(None),
                }
            }
            Err(error) if error.lost() => match retaken(shared, &open.claim) {
                Some(claim) => open.claim = claim,
                None => return Ok(None),
            },
            Err(error) => return Err(failed(error)),
        }
    }
    Ok(None)
}

fn retaken(shared: &Shared, claim: &Claim) -> Option<Claim> {
    let servers = shared.config.servers.as_ref()?;
    let taken = servers.take(&shared.store, &claim.name).ok().flatten()?;
    shared.places.claimed(&taken);
    Some(taken)
}

pub fn forget_object(shared: &Shared, key: Option<&str>) {
    let Some(key) = key.and_then(|key| Key::new(key).ok()) else { return };
    if let Err(error) = shared.config.objects.now().delete(&key) {
        tracing::warn!(%error, "an older save could not be removed");
    }
}

pub fn keep(shared: &Shared, open: &mut Open) -> Result<bool, Unkept> {
    if !open.path.is_dir() {
        return Ok(false);
    }
    let mut seen = looked(shared, &open.path);
    for _ in 1..TRIES {
        if !matches!(&seen, Err(problem) if !problem.lasting()) {
            break;
        }
        std::thread::sleep(AGAIN);
        seen = looked(shared, &open.path);
    }
    let seen = seen.map_err(|problem| Unkept::of(&problem))?;
    let fingerprint = seen.manifest.fingerprint.clone();
    let saved = open.row.number > 0 && open.row.work.unsaved.is_none();
    let as_brought = names::note(&shared.config.data, &open.row.place)
        .is_some_and(|note| note.number == open.row.number && note.fingerprint == fingerprint);
    if saved && (open.row.work.fingerprint == fingerprint || as_brought) {
        return noted(shared, open, &fingerprint);
    }
    let mut work = KeptWork { fingerprint: fingerprint.clone(), excluded: shown(&seen), ..KeptWork::default() };
    if seen.pristine() {
        work.pristine = true;
    } else {
        let name = format!("{}-{}", open.row.number + 1, uuid::Uuid::new_v4().simple());
        let key = key(&open.row.place, &name).map_err(|error| Unkept::Now(error.to_string()))?;
        let sent = sent(shared, seen, key)?;
        work.object = Some(sent.key.as_str().to_owned());
        work.sha256 = sent.sha256;
        work.size = sent.size;
    }
    let before = open.row.work.object.clone();
    match committed(shared, open, &work) {
        Ok(Some(row)) => {
            open.row = row;
            forget_object(shared, before.as_deref().filter(|before| Some(*before) != work.object.as_deref()));
            noted(shared, open, &fingerprint)?;
            Ok(true)
        }
        Ok(None) => {
            forget_object(shared, work.object.as_deref());
            Err(Unkept::Overtaken)
        }
        Err(error) => {
            forget_object(shared, work.object.as_deref());
            Err(error)
        }
    }
}

fn noted(shared: &Shared, open: &Open, fingerprint: &str) -> Result<bool, Unkept> {
    let note = Note {
        place: open.row.place.clone(),
        number: open.row.number,
        fingerprint: fingerprint.to_owned(),
        bringing: false,
        brought: open.brought,
    };
    names::keep_note(&shared.config.data, &note).map_err(|error| Unkept::Now(error.to_string()))?;
    Ok(false)
}

pub fn told(shared: &Shared, open: &mut Open, unkept: &Unkept) -> Option<String> {
    let (why, lasting) = match unkept {
        Unkept::Lasting(why) => (why.clone(), true),
        Unkept::Now(why) => (why.clone(), false),
        Unkept::Overtaken => {
            tracing::warn!(place = open.row.place, "another server went on with this folder; what this one had stays here");
            return None;
        }
    };
    tracing::warn!(place = open.row.place, why, "the work in a folder could not be saved");
    if let Err(error) = shared.store.work_unsaved(&open.claim, &open.row.place, Some(&why), lasting) {
        tracing::warn!(%error, "that the work in a folder is only here could not be recorded");
    } else if let Ok(Some(row)) = shared.store.work_place(&open.row.place)
        && row.epoch == open.row.epoch
    {
        open.row = row;
    }
    Some(why)
}

pub fn set_aside(shared: &Shared, place: &str, folder: &Path) -> Result<(), Unkept> {
    let seen = looked(shared, folder).map_err(|problem| Unkept::of(&problem))?;
    let name = format!("{SUPERSEDED}-{}", uuid::Uuid::new_v4().simple());
    let key = key(place, &name).map_err(|error| Unkept::Now(error.to_string()))?;
    let sent = sent(shared, seen, key)?;
    tracing::warn!(place, object = %sent.key, "what another server overtook was set aside in the storage");
    Ok(())
}
