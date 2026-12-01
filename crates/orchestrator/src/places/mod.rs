mod gate;
mod janitor;
mod keep;
pub mod names;
mod open;
pub mod repository;
mod settings;
mod spec;

pub use settings::Settings;
pub use spec::{Make, Spec};

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use domain::permission::hard::Floor;
use domain::workflow::{ItemId, WorkItem};
use platform::CancellationToken;
use serde_json::Value;
use store::fence::Claim;
use tokio::runtime::Handle;

use crate::agent::{Failure, blocking};
use crate::shared::Shared;
use repository::retry;
use spec::Open;

const CLAIM: &str = "place/";
const ASKED_EVERY: Duration = Duration::from_millis(250);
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
    claims: Mutex<HashMap<String, Claim>>,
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
        locked(&self.claims).insert(claim.name.clone(), claim.clone());
    }

    fn unclaimed(&self, claim: &Claim) {
        locked(&self.claims).remove(&claim.name);
    }

    pub fn holds(&self, name: &str) -> bool {
        locked(&self.claims).contains_key(&format!("{CLAIM}{name}"))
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
        let claim = open.claim.clone();
        let releasing = Arc::clone(&shared);
        let _ = tokio::task::spawn_blocking(move || released(&releasing, &claim)).await;
        open.users = 0;
    }
    drop(leaving);
    why
}

fn released(shared: &Shared, claim: &Claim) {
    if let Err(error) = shared.store.release_claim(claim) {
        tracing::warn!(%error, "the claim of a folder could not be released; it lapses by itself");
    }
    shared.places.unclaimed(claim);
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
        (open, why)
    });
    done.await.unwrap_or_else(|error| {
        let (claim, row, path, users, brought) = fallback;
        (Open { claim, row, path, users, brought }, Some(error.to_string()))
    })
}

async fn claimed(shared: &Arc<Shared>, spec: &Spec, given_up: &CancellationToken) -> Result<Claim, Failure> {
    let servers = shared.config.servers.clone().ok_or_else(|| retry(spec.name.clone()))?;
    let until = tokio::time::Instant::now() + spec.wait;
    loop {
        let (store, servers, name) = (Arc::clone(&shared.store), servers.clone(), format!("{CLAIM}{}", spec.name));
        let asked = blocking(move || servers.take(&store, &name)).await?;
        match asked {
            Ok(Some(claim)) => {
                shared.places.claimed(&claim);
                return Ok(claim);
            }
            Ok(None) if tokio::time::Instant::now() >= until => {
                return Err(retry(crate::texts::work_busy(spec.language, &spec.name)));
            }
            Ok(None) => tokio::select! {
                () = tokio::time::sleep(ASKED_EVERY) => {}
                () = given_up.cancelled() => return Err(retry(crate::texts::work_busy(spec.language, &spec.name))),
            },
            Err(error) => return Err(retry(error.to_string())),
        }
    }
}

async fn opened(shared: &Arc<Shared>, spec: &Spec, given_up: &CancellationToken) -> Result<Open, Failure> {
    let claim = claimed(shared, spec, given_up).await?;
    let (opener, wanted, held) = (Arc::clone(shared), spec.clone(), claim.clone());
    blocking(move || {
        let open = open::open(&opener, &wanted, held);
        if open.is_err() {
            released(&opener, &claim);
        }
        open
    })
    .await?
}

async fn entering(shared: Arc<Shared>, spec: Spec, given_up: CancellationToken) -> Result<Entered, Failure> {
    let mut slot = shared.places.slot(&spec.name).lock_owned().await;
    let mut open = match slot.take() {
        Some(open) => open,
        None => opened(&shared, &spec, &given_up).await?,
    };
    let resetting = Arc::clone(&shared);
    let (kept, reset) = blocking(move || {
        let reset = open::reset(&resetting, &mut open);
        open.users += 1;
        (open, reset)
    })
    .await?;
    let (roots, excluded, brought) = (kept.row.work.roots.clone(), kept.row.work.excluded.clone(), kept.brought);
    *slot = Some(kept);
    drop(slot);
    let entered = Entered { shared, runtime: Handle::current(), spec, left: false, roots, excluded, brought };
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

    pub fn told(&self, data: &Path) -> Option<String> {
        let moved: Vec<&Entered> = self.entered.iter().filter(|entered| entered.brought).collect();
        if moved.is_empty() {
            return None;
        }
        let mut lines = vec![crate::texts::MOVED.to_owned()];
        for entered in moved {
            lines.push(format!("- {}", entered.spec.path.display()));
            let before = entered.roots.iter().filter(|root| Path::new(root.as_str()) != data);
            lines.extend(before.map(|root| format!("  - before: {root}/{}", entered.spec.name)));
            if !entered.excluded.is_empty() {
                lines.push(format!("  - not brought: {}", entered.excluded.join(", ")));
            }
        }
        Some(lines.join("\n"))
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
                tokio::spawn(saved_in(Arc::clone(shared), name));
            }
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn saved_in(shared: Arc<Shared>, claim: String) {
    let Some(name) = claim.strip_prefix(CLAIM) else { return };
    let Ok(mut slot) = shared.places.slot(name).try_lock_owned() else { return };
    let Some(open) = slot.take() else { return };
    let spec = standing_spec(&shared, &open);
    let (open, _) = saved(&shared, open, &spec).await;
    *slot = Some(open);
}

pub fn watch(shared: &Arc<Shared>) {
    let Some(servers) = shared.config.servers.clone() else { return };
    tokio::spawn(renewing(Arc::downgrade(shared), servers));
    if let Some(every) = shared.config.places.every {
        let saver = Arc::clone(shared);
        shared.spawn(async move { saving(saver, every).await });
    }
    if let Some(every) = shared.config.places.sweep {
        let sweeper = Arc::clone(shared);
        shared.spawn(async move { janitor::sweeping(sweeper, every).await });
    }
    if !shared.config.focused {
        shared.spawn(repository::warm(Arc::clone(shared)));
    }
}

async fn renewing(shared: Weak<Shared>, servers: sync::Servers) {
    loop {
        tokio::time::sleep(servers.renew).await;
        let Some(shared) = shared.upgrade() else { return };
        let claims: Vec<Claim> = locked(&shared.places.claims).values().cloned().collect();
        if claims.is_empty() {
            if shared.token.is_cancelled() && shared.places.all_left() {
                return;
            }
            continue;
        }
        let held = servers.milliseconds();
        let renewed = tokio::task::spawn_blocking(move || {
            for claim in claims {
                if let Err(error) = claim.renew(shared.store.database(), held) {
                    tracing::warn!(%error, "the claim of a folder could not be renewed");
                }
            }
        });
        let _ = renewed.await;
    }
}

async fn saving(shared: Arc<Shared>, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        let started = Instant::now();
        for claim in shared.places.names() {
            saved_in(Arc::clone(&shared), claim).await;
        }
        unsaved_again(&shared).await;
        tokio::time::sleep(started.elapsed().saturating_mul(4)).await;
    }
}

fn standing_spec(shared: &Shared, open: &Open) -> Spec {
    Spec {
        name: open.row.place.clone(),
        path: open.path.clone(),
        owner: open.row.owner.clone(),
        item: open.row.item.clone(),
        repository: open.row.work.repository.clone(),
        make: Make::Standing,
        language: shared.store.language().unwrap_or_default(),
        wait: Duration::ZERO,
    }
}

async fn unsaved_again(shared: &Arc<Shared>) {
    let waiting: Vec<Spec> = locked(&shared.places.unsaved).values().cloned().collect();
    for spec in waiting {
        if shared.places.holds(&spec.name) {
            continue;
        }
        let spec = Spec { make: Make::Standing, wait: Duration::ZERO, ..spec };
        if let Ok(entered) = enter(shared, spec).await {
            entered.settle().await;
        }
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

impl crate::api::Orchestrator {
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
        let known = shared.store.work_place(&name).map_err(|error| error.to_string())?;
        let item = known.as_ref().map(|row| row.item.clone()).unwrap_or_default();
        let spec = Spec {
            path: names::path(&shared.config.data, &name),
            owner: known.as_ref().filter(|row| row.owner.is_empty()).map_or(owner, |row| row.owner.as_str()).to_owned(),
            repository: known.and_then(|row| row.work.repository),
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
