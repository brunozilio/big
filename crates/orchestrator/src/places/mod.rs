mod aside;
pub(crate) mod claims;
mod gate;
mod gone;
mod janitor;
mod keep;
mod linked;
pub mod names;
mod open;
mod pace;
mod presence;
pub mod repository;
mod settings;
mod spec;

pub use settings::Settings;
pub use spec::{Make, Spec};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use domain::permission::hard::Floor;
use domain::workflow::{ItemId, WorkItem};
use platform::CancellationToken;
use serde_json::Value;
use store::fence::Claim;
use store::{KeptRepository, LostWork};
use tokio::runtime::Handle;

use crate::agent::Failure;
use claims::{claimed, guarded, released};
use open::Unopened;
use crate::shared::Shared;
use repository::retry;
use spec::Open;

const CLAIM: &str = "place/";
const ASKED_EVERY: Duration = Duration::from_millis(250);
const UNSAVED_EVERY: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(20);
const QUIET: Duration = Duration::from_secs(10);
const LAST_CALL: Duration = Duration::from_secs(7);
const SOON: Duration = Duration::from_secs(8);
const QUIET_STOPPING: Duration = Duration::from_secs(4);
const AT_ONCE: usize = 2;
const AT_ONCE_STOPPING: usize = 4;
const DEEPEST: usize = 16;

type Slot = Arc<tokio::sync::Mutex<Option<Open>>>;

#[derive(Debug)]
pub struct Places {
    slots: Mutex<HashMap<String, Slot>>,
    claims: Mutex<HashMap<String, (Claim, Instant)>>,
    late: Mutex<BTreeSet<String>>,
    present: Mutex<Option<Claim>>,
    behind: Mutex<BTreeSet<String>>,
    leaving: Mutex<HashMap<String, usize>>,
    unsaved: Mutex<BTreeMap<String, Spec>>,
    refused: Mutex<HashMap<PathBuf, (Instant, String)>>,
    floor: OnceLock<Arc<Floor>>,
    saving: Arc<gate::Gate>,
}

impl Default for Places {
    fn default() -> Places {
        Places {
            slots: Mutex::default(),
            claims: Mutex::default(),
            late: Mutex::default(),
            present: Mutex::default(),
            behind: Mutex::default(),
            leaving: Mutex::default(),
            unsaved: Mutex::default(),
            refused: Mutex::default(),
            floor: OnceLock::new(),
            saving: Arc::default(),
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Places {
    fn slot(&self, name: &str) -> Slot {
        Arc::clone(locked(&self.slots).entry(name.to_owned()).or_default())
    }

    fn names(&self) -> Vec<String> {
        locked(&self.claims).keys().cloned().collect()
    }

    pub fn claimed(&self, claim: &Claim) {
        locked(&self.late).remove(&claim.name);
        locked(&self.claims).insert(claim.name.clone(), (claim.clone(), Instant::now()));
    }

    fn unclaimed(&self, claim: &Claim) {
        locked(&self.late).remove(&claim.name);
        locked(&self.claims).remove(&claim.name);
    }

    pub fn holds(&self, name: &str) -> bool {
        let name = format!("{CLAIM}{name}");
        locked(&self.claims).contains_key(&name) && !locked(&self.late).contains(&name)
    }

    fn leaves(&self, user: &str) -> usize {
        locked(&self.leaving).get(user).copied().unwrap_or(0)
    }

    fn all_left(&self) -> bool {
        locked(&self.leaving).is_empty()
    }
}

struct Leaving {
    shared: Arc<Shared>,
    user: String,
}

impl Leaving {
    fn of(shared: &Arc<Shared>, user: &str) -> Leaving {
        *locked(&shared.places.leaving).entry(user.to_owned()).or_default() += 1;
        Leaving { shared: Arc::clone(shared), user: user.to_owned() }
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        let mut leaving = locked(&self.shared.places.leaving);
        if let Some(count) = leaving.get_mut(&self.user) {
            *count -= 1;
            if *count == 0 {
                leaving.remove(&self.user);
            }
        }
    }
}

#[derive(Debug)]
pub struct Entered {
    shared: Arc<Shared>,
    runtime: Handle,
    spec: Spec,
    left: bool,
    pub roots: Vec<String>,
    pub excluded: Vec<String>,
    pub brought: bool,
    pub lost: Option<LostWork>,
}

impl Entered {
    pub async fn settle(mut self) -> Option<String> {
        self.left = true;
        let leaving = Leaving::of(&self.shared, &self.spec.item);
        let work = leave(Arc::clone(&self.shared), self.spec.clone(), leaving);
        self.runtime.spawn(work).await.ok().flatten()
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        if self.left {
            return;
        }
        let (shared, spec) = (Arc::clone(&self.shared), self.spec.clone());
        let leaving = Leaving::of(&shared, &spec.item);
        self.runtime.spawn(async move {
            calm(&shared, &spec.item).await;
            leave(shared, spec, leaving).await;
        });
    }
}

async fn calm(shared: &Shared, item: &str) {
    let item = ItemId::from(item);
    let began = tokio::time::Instant::now();
    let enough = || began.elapsed() > if shared.token.is_cancelled() { QUIET_STOPPING } else { QUIET };
    while shared.ownership.working_for(&item) > 1 && !enough() {
        tokio::time::sleep(POLL).await;
    }
}

async fn leave(shared: Arc<Shared>, spec: Spec, leaving: Leaving) -> Option<String> {
    let mut slot = shared.places.slot(&spec.name).lock_owned().await;
    let mut open = slot.take()?;
    open.users = open.users.saturating_sub(1);
    let (mut open, why) = saved(&shared, open, &spec).await;
    if open.users > 0 {
        *slot = Some(open);
    } else {
        let (claim, row) = (open.claim.clone(), open.row.clone());
        let releasing = Arc::clone(&shared);
        let whole = why.is_none();
        let _ = tokio::task::spawn_blocking(move || {
            if whole && let Err(error) = releasing.store.close_work_place(&claim, &row) {
                tracing::warn!(%error, "that a folder was left whole could not be recorded");
            }
            released(&releasing, &claim);
        })
        .await;
        open.users = 0;
    }
    drop(leaving);
    why
}

fn risk(open: &Open) -> u64 {
    if open.row.number == 0 {
        return u64::MAX;
    }
    u64::try_from(crate::shared::now_ms().saturating_sub(open.row.at)).unwrap_or(0)
}

async fn saved(shared: &Arc<Shared>, open: Open, spec: &Spec) -> (Open, Option<String>) {
    let stopping = shared.token.is_cancelled();
    let most = if stopping { AT_ONCE_STOPPING } else { AT_ONCE };
    let pass = shared.places.saving.pass(risk(&open), most, stopping).await;
    let (saver, spec) = (Arc::clone(shared), spec.clone());
    let before = open.row.work.unsaved.is_some();
    let fallback = (open.claim.clone(), open.row.clone(), open.path.clone(), open.users, open.brought);
    let done = tokio::task::spawn_blocking(move || {
        let _pass = pass;
        let mut open = open;
        let why = match keep::keep(&saver, &mut open) {
            Ok(_) => {
                locked(&saver.places.unsaved).remove(&spec.name);
                None
            }
            Err(unkept) => {
                let why = keep::told(&saver, &mut open, &unkept);
                if why.is_some() {
                    locked(&saver.places.unsaved).insert(spec.name.clone(), spec);
                }
                why
            }
        };
        if open.row.work.unsaved.is_some() != before {
            told_item(&saver, &open.row.item);
        }
        (open, why)
    });
    done.await.unwrap_or_else(|error| {
        let (claim, row, path, users, brought) = fallback;
        (Open { claim, row, path, users, brought }, Some(error.to_string()))
    })
}

fn told_item(shared: &Shared, item: &str) {
    if !item.is_empty() {
        shared.emit(crate::OrchestratorEvent::ItemChanged { item: ItemId::from(item), version: 0 });
    }
}

async fn opened(shared: &Arc<Shared>, spec: &Spec, given_up: &CancellationToken) -> Result<Open, Failure> {
    let until = tokio::time::Instant::now() + spec.wait;
    loop {
        let claim = claimed(shared, spec, until, given_up).await?;
        let (opener, wanted, held) = (Arc::clone(shared), spec.clone(), claim.clone());
        let waits = match guarded(shared, &claim, move || open::open(&opener, &wanted, held)).await? {
            Ok(open) => {
                if open.row.work.lost.is_some() {
                    told_item(shared, &open.row.item);
                }
                return Ok(open);
            }
            Err(Unopened::Wait(failure)) => failure,
            Err(Unopened::Said(failure)) => return Err(failure),
            Err(Unopened::Offered(why, _)) => return Err(Failure::Blocked(why)),
        };
        if tokio::time::Instant::now() >= until {
            return Err(waits);
        }
        tokio::select! {
            () = tokio::time::sleep(UNSAVED_EVERY) => {}
            () = given_up.cancelled() => return Err(waits),
        }
    }
}

async fn entering(shared: Arc<Shared>, spec: Spec, given_up: CancellationToken) -> Result<Entered, Failure> {
    let mut slot = shared.places.slot(&spec.name).lock_owned().await;
    let mut open = match slot.take() {
        Some(open) => open,
        None => opened(&shared, &spec, &given_up).await?,
    };
    let resetting = Arc::clone(&shared);
    let claim = open.claim.clone();
    let made = guarded(&shared, &claim, move || {
        let reset = open::reset(&resetting, &mut open);
        open.users += 1;
        Ok::<_, Failure>((open, reset))
    });
    let (kept, reset) = made.await??;
    let lost = kept.row.work.lost.clone();
    let (roots, excluded, brought) = (kept.row.work.roots.clone(), kept.row.work.excluded.clone(), kept.brought);
    *slot = Some(kept);
    drop(slot);
    let entered = Entered { shared, runtime: Handle::current(), spec, left: false, roots, excluded, brought, lost };
    reset.map(|()| entered)
}

pub async fn enter(shared: &Arc<Shared>, spec: Spec) -> Result<Entered, Failure> {
    let given_up = shared.token.child_token();
    let _giving_up = given_up.clone().drop_guard();
    let going = tokio::spawn(entering(Arc::clone(shared), spec, given_up));
    going.await.map_err(|error| retry(error.to_string()))?
}

#[derive(Debug, Default)]
pub struct Stay {
    entered: Vec<Entered>,
    after: Vec<Spec>,
}

impl Stay {
    pub fn add(&mut self, entered: Entered) {
        self.entered.push(entered);
    }

    pub fn afterwards(&mut self, spec: Spec) {
        self.after.push(spec);
    }

    pub fn join(&mut self, other: Stay) {
        self.entered.extend(other.entered);
        self.after.extend(other.after);
    }

    pub async fn settle(self, shared: &Arc<Shared>) -> Option<String> {
        let mut why = None;
        for entered in self.entered {
            why = why.or(entered.settle().await);
        }
        for spec in self.after {
            match enter(shared, spec).await {
                Ok(entered) => why = why.or(entered.settle().await),
                Err(error) => why = why.or(Some(error.text())),
            }
        }
        why
    }

    fn lost(&self) -> impl Iterator<Item = (&Entered, &LostWork)> {
        self.entered.iter().filter_map(|entered| Some((entered, entered.lost.as_ref()?)))
    }

    pub fn told(&self, data: &Path) -> Option<String> {
        let mut lines = Vec::new();
        let moved: Vec<&Entered> = self.entered.iter().filter(|entered| entered.brought).collect();
        if !moved.is_empty() {
            lines.push(crate::texts::MOVED.to_owned());
        }
        for entered in moved {
            lines.push(format!("- {}", entered.spec.path.display()));
            let before = entered.roots.iter().filter(|root| Path::new(root.as_str()) != data);
            lines.extend(before.map(|root| format!("  - before: {root}/{}", entered.spec.name)));
            if !entered.excluded.is_empty() {
                lines.push(format!("  - not brought: {}", entered.excluded.join(", ")));
            }
        }
        if self.lost().next().is_some() {
            lines.push(crate::texts::LOST.to_owned());
        }
        for (entered, lost) in self.lost() {
            let told = crate::texts::lost_to_agent(lost.since, &lost.why);
            lines.push(format!("- {}: {told}", entered.spec.path.display()));
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    pub fn told_person(&self) -> Option<String> {
        let said = |(entered, lost): (&Entered, &LostWork)| {
            crate::texts::work_lost(entered.spec.language, lost.since, &lost.why)
        };
        let lines: Vec<String> = self.lost().map(said).collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    pub fn heard(&self) {
        for (entered, lost) in self.lost() {
            if let Err(error) = entered.shared.store.told_lost(&entered.spec.name, lost) {
                tracing::warn!(%error, "that what was lost was told could not be recorded; it is told again");
            }
            told_item(&entered.shared, &entered.spec.item);
        }
    }
}

pub fn bring_now(shared: &Arc<Shared>, name: &str, owner: &str) -> Result<(), Failure> {
    let spec = Spec {
        name: name.to_owned(),
        path: names::path(&shared.config.data, name),
        owner: owner.to_owned(),
        item: String::new(),
        repository: None,
        make: Make::Standing,
        language: shared.store.language().unwrap_or_default(),
        wait: shared.config.places.wait,
    };
    let entering = Arc::clone(shared);
    let runtime = Handle::try_current().map_err(|error| retry(error.to_string()))?;
    runtime.block_on(async move {
        let entered = enter(&entering, spec).await?;
        entered.settle().await;
        Ok(())
    })
}

pub async fn all_left(shared: &Shared, item: &ItemId, within: Duration) {
    let until = tokio::time::Instant::now() + within;
    while shared.places.leaves(item.as_str()) > 0 && tokio::time::Instant::now() < until {
        tokio::time::sleep(POLL).await;
    }
}

pub async fn all_saved(shared: &Arc<Shared>, until: tokio::time::Instant) {
    let mut hurried = false;
    loop {
        if shared.places.all_left() && locked(&shared.places.claims).is_empty() {
            return;
        }
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            tracing::warn!("some work could not be saved before this server stopped; it goes on from its last save");
            return;
        }
        if left < LAST_CALL && !hurried {
            hurried = true;
            for name in shared.places.names() {
                tokio::spawn(pace::saved_in(Arc::clone(shared), name));
            }
        }
        tokio::time::sleep(POLL).await;
    }
}

pub fn watch(shared: &Arc<Shared>) {
    let Some(servers) = shared.config.servers.clone() else { return };
    tokio::spawn(claims::renewing(Arc::downgrade(shared), servers));
    let every = shared.config.places.every;
    let saver = Arc::clone(shared);
    shared.spawn(async move { pace::going(saver, every).await });
    if let Some(every) = shared.config.places.sweep {
        let sweeper = Arc::clone(shared);
        shared.spawn(async move { janitor::sweeping(sweeper, every).await });
    }
    if !shared.config.focused {
        shared.spawn(repository::warm(Arc::clone(shared)));
    }
}

pub fn spec(shared: &Shared, item: &WorkItem, name: String, make: Make) -> Spec {
    Spec {
        path: names::path(&shared.config.data, &name),
        name,
        owner: crate::owners::of(&shared.store, item),
        item: item.id.as_str().to_owned(),
        repository: None,
        make,
        language: crate::agent::language_of(shared, &item.input),
        wait: shared.config.places.wait,
    }
}

pub fn expected(item: &WorkItem, repository: &str, branch: &str) -> Option<String> {
    let mut found: Vec<(u64, &Value)> = item
        .effects
        .values()
        .filter_map(|entry| match &entry.outcome {
            Some(domain::effect::EffectOutcome::Ok { value }) => Some((entry.request.key.seq, value)),
            _ => None,
        })
        .collect();
    found.sort_by_key(|(seq, _)| *seq);
    found.into_iter().rev().find_map(|(_, value)| {
        let listed = value["repositories"].as_array()?;
        let known = listed.iter().find(|known| known["id"] == repository && known["branch"] == branch)?;
        known["commit"].as_str().map(str::to_owned)
    })
}

pub fn roots(shared: &Shared, item: &WorkItem) -> Vec<String> {
    let here = shared.config.data.to_string_lossy().into_owned();
    let mut found: Vec<String> = Vec::new();
    let mut current = Some(item.clone());
    for _ in 0..DEEPEST {
        let Some(item) = current else { break };
        let rows = shared.store.work_places_of(item.id.as_str()).unwrap_or_default();
        for root in rows.into_iter().flat_map(|row| row.work.roots) {
            if root != here && !found.contains(&root) {
                found.push(root);
            }
        }
        current = item.parent.as_ref().and_then(|parent| shared.store.item(parent).ok().flatten());
    }
    found
}

pub fn current(shared: &Shared, name: &str) -> bool {
    if shared.config.servers.is_none() || shared.places.holds(name) {
        return true;
    }
    let Ok(Some(row)) = shared.store.work_place(name) else { return true };
    let here = names::disk(&shared.config.data).is_ok_and(|disk| disk == row.disk);
    here || names::note(&shared.config.data, name).is_some_and(|note| note.number == row.number && !note.bringing)
}

pub use janitor::{let_go, swept};

async fn kept_alone(shared: &Arc<Shared>, kept: &KeptRepository) {
    let Some(name) = kept.place.clone() else { return };
    let spec = Spec {
        path: names::path(&shared.config.data, &name),
        name,
        owner: kept.owner.clone(),
        item: String::new(),
        repository: Some(KeptRepository { branch: None, ..kept.clone() }),
        make: Make::Standing,
        language: shared.store.language().unwrap_or_default(),
        wait: SOON,
    };
    match enter(shared, spec).await {
        Ok(entered) => drop(entered.settle().await),
        Err(error) => tracing::warn!(?error, "the repository of a folder could not be kept for the other servers"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Unsaved,
    Lost,
}

impl crate::api::Orchestrator {
    pub fn work_trouble(&self, item: &ItemId) -> Option<Trouble> {
        self.shared.config.servers.as_ref()?;
        let rows = self.shared.store.work_places_of(item.as_str()).ok()?;
        if rows.iter().any(|row| row.work.lost.is_some()) {
            return Some(Trouble::Lost);
        }
        rows.iter().any(|row| row.work.unsaved.is_some()).then_some(Trouble::Unsaved)
    }

    pub async fn stay(&self, folder: &Path, owner: &str) -> std::result::Result<Option<Stay>, String> {
        let shared = &self.shared;
        if shared.config.servers.is_none() {
            return Ok(None);
        }
        let language = shared.store.language().unwrap_or_default();
        let here = names::here(&shared.config.data, folder);
        let Some(name) = names::named(&shared.config.data, &here) else {
            let why = crate::texts::never_saved(language);
            let told = || crate::texts::work_elsewhere(language, &folder.display().to_string(), why);
            return if folder.is_dir() { Ok(None) } else { Err(told()) };
        };
        let mut known = shared.store.work_place(&name).map_err(|error| error.to_string())?;
        if let Some(offer) = known.as_ref().filter(|row| row.item.is_empty()).and_then(|row| row.work.offered.clone()) {
            shared.store.accept_work(&name, &offer.said).map_err(|error| error.to_string())?;
            known = shared.store.work_place(&name).map_err(|error| error.to_string())?;
        }
        let path = names::path(&shared.config.data, &name);
        let (looking, at, asking) = (Arc::clone(shared), path.clone(), owner.to_owned());
        let found = crate::agent::blocking(move || linked::repository_of(&looking, &at, &asking));
        let found = found.await.map_err(Failure::text)?;
        if let Some(found) = found.as_ref().filter(|found| found.remote.is_none() && found.place.as_ref() != Some(&name)) {
            kept_alone(shared, found).await;
        }
        let item = known.as_ref().map(|row| row.item.clone()).unwrap_or_default();
        let spec = Spec {
            path,
            owner: known.as_ref().filter(|row| row.owner.is_empty()).map_or(owner, |row| row.owner.as_str()).to_owned(),
            repository: found.or_else(|| known.and_then(|row| row.work.repository)),
            name,
            item,
            make: Make::Standing,
            language,
            wait: SOON,
        };
        let entered = enter(shared, spec).await.map_err(Failure::text)?;
        let mut stay = Stay::default();
        stay.add(entered);
        Ok(Some(stay))
    }

    pub async fn repository_folder(&self, application: &store::Application, id: &str) -> std::result::Result<Option<PathBuf>, String> {
        let shared = &self.shared;
        let Ok(value) = serde_json::to_value(application) else { return Ok(None) };
        let input = serde_json::json!({ "application": value });
        let listed = repository::located(shared, &input, crate::repos::of_input(&input, None));
        let Some(checkout) = listed.into_iter().find(|checkout| checkout.id == id) else { return Ok(None) };
        match repository::ready(shared, &input, &checkout).await.map_err(Failure::text)? {
            Some(ready) => Ok(Some(ready.folder)),
            None => Ok(checkout.directory.filter(|folder| folder.is_dir())),
        }
    }

    pub async fn keep_repositories(&self, application: &store::Application) {
        let shared = &self.shared;
        if shared.config.servers.is_none() {
            return;
        }
        let Ok(value) = serde_json::to_value(application) else { return };
        let input = serde_json::json!({ "application": value });
        for checkout in repository::located(shared, &input, crate::repos::of_input(&input, None)) {
            let kept = async {
                let Some(ready) = repository::ready(shared, &input, &checkout).await? else { return Ok(()) };
                let Some(name) = ready.kept.place.clone().filter(|_| ready.alone()) else { return Ok(()) };
                let spec = Spec {
                    name,
                    path: ready.folder,
                    owner: ready.kept.owner.clone(),
                    item: String::new(),
                    repository: Some(ready.kept),
                    make: Make::Standing,
                    language: shared.store.language().unwrap_or_default(),
                    wait: SOON,
                };
                enter(shared, spec).await?.settle().await;
                Ok::<(), Failure>(())
            };
            if let Err(error) = kept.await {
                tracing::warn!(?error, repository = checkout.name, "a repository could not be kept for the other servers");
            }
        }
    }
}

#[cfg(test)]
pub async fn save_now(shared: &Arc<Shared>, place: &str) {
    pace::saved_in(Arc::clone(shared), format!("{CLAIM}{place}")).await;
}

#[cfg(test)]
pub mod testing {
    pub use super::aside::overtaken;
    pub use super::keep::forget_object;
}
