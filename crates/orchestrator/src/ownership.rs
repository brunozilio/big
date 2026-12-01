use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use domain::workflow::{ItemId, WorkItem};
use platform::CancellationToken;
use store::fence::{Claim, Listener};
use store::{Change, Changed};
use tokio::sync::mpsc;

use crate::error::Result;
use crate::events::{OrchestratorEvent, Wake};
use crate::shared::Shared;

pub const ITEM: &str = "item/";
const WORK: &str = "work/";
const FORGOTTEN: Duration = Duration::from_secs(86_400);
const FORGET_EVERY: u64 = 600;
const PLACE_WAIT: Duration = Duration::from_millis(300);

#[derive(Debug, Clone)]
pub struct Owned {
    pub claim: Arc<Claim>,
    pub lost: CancellationToken,
    pub working: Arc<()>,
}

impl Owned {
    fn of(claim: Claim) -> Owned {
        Owned { claim: Arc::new(claim), lost: CancellationToken::new(), working: Arc::default() }
    }
}

#[derive(Debug, Default)]
pub struct Ownership {
    owned: Mutex<HashMap<ItemId, Owned>>,
    known: Mutex<HashMap<ItemId, u64>>,
    newest: AtomicI64,
    closed: AtomicBool,
    listener: OnceLock<Listener>,
}

pub enum Taken {
    Alone,
    Owned(Owned),
    Elsewhere,
}

impl Ownership {
    fn owned(&self) -> MutexGuard<'_, HashMap<ItemId, Owned>> {
        self.owned.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn known(&self) -> MutexGuard<'_, HashMap<ItemId, u64>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn know(&self, item: &ItemId, version: u64) {
        let mut known = self.known();
        let at = known.entry(item.clone()).or_default();
        *at = version.max(*at);
    }

    fn current(&self) -> Option<Owned> {
        let claim = store::fence::current()?;
        self.owned().values().find(|owned| *owned.claim == *claim).cloned()
    }

    pub fn working(&self) -> Option<Arc<()>> {
        self.current().map(|owned| owned.working)
    }

    pub fn losing(&self) -> CancellationToken {
        self.current().map(|owned| owned.lost).unwrap_or_default()
    }

    pub fn working_for(&self, item: &ItemId) -> usize {
        self.owned().get(item).map_or(0, |owned| Arc::strong_count(&owned.working).saturating_sub(1))
    }

    pub fn wrote(&self, item: &ItemId, before: u64, after: u64) {
        let mut known = self.known();
        let at = known.entry(item.clone()).or_default();
        if *at == before {
            *at = after;
        }
    }

    pub fn lost(&self, claim: Option<&Claim>) {
        let Some(claim) = claim else { return };
        for owned in self.owned().values().filter(|owned| *owned.claim == *claim) {
            owned.lost.cancel();
        }
    }

    fn renewed(&self, before: &[Owned], standing: &[Claim]) {
        let standing: BTreeSet<(&str, i64)> = standing.iter().map(|claim| (claim.name.as_str(), claim.epoch)).collect();
        for owned in before {
            if !standing.contains(&(owned.claim.name.as_str(), owned.claim.epoch)) {
                owned.lost.cancel();
            }
        }
    }
}

pub fn take(shared: &Shared, item: &ItemId) -> Result<Taken> {
    let Some(servers) = &shared.config.servers else { return Ok(Taken::Alone) };
    let Some(claim) = servers.take(&shared.store, &format!("{ITEM}{item}"))? else { return Ok(Taken::Elsewhere) };
    let mut owned = shared.ownership.owned();
    let kept = owned.entry(item.clone()).and_modify(|kept| {
        if *kept.claim != claim {
            kept.lost.cancel();
            *kept = Owned::of(claim.clone());
        }
    });
    Ok(Taken::Owned(kept.or_insert_with(|| Owned::of(claim.clone())).clone()))
}

#[cfg(test)]
pub fn held(shared: &Shared, item: &ItemId) -> Option<Arc<Claim>> {
    shared.ownership.owned().get(item).map(|owned| Arc::clone(&owned.claim))
}

pub fn disown(shared: &Shared, item: &ItemId, owned: &Owned) {
    let mut all = shared.ownership.owned();
    if all.get(item).is_some_and(|kept| *kept.claim == *owned.claim) {
        all.remove(item);
    }
    drop(all);
    if let Err(error) = shared.store.release_claim(&owned.claim) {
        tracing::warn!(%error, %item, "the claim of an item could not be released; it lapses by itself");
    }
}

#[derive(Debug)]
pub struct Place {
    shared: Arc<Shared>,
    claim: Claim,
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Err(error) = self.shared.store.release_claim(&self.claim) {
            tracing::warn!(%error, "a place to work could not be given back; it lapses by itself");
        }
    }
}

pub async fn place(shared: &Arc<Shared>, item: &ItemId) -> Option<Place> {
    let servers = shared.config.servers.clone()?;
    let most = shared.config.limits.max_parallel_items;
    loop {
        let (asking, name, asker) = (Arc::clone(shared), format!("{WORK}{item}"), servers.clone());
        let asked = tokio::task::spawn_blocking(move || {
            asking.store.take_claim_among((WORK, most), &name, &asker.holder, asker.milliseconds())
        });
        match asked.await {
            Ok(Ok(Some(claim))) => return Some(Place { shared: Arc::clone(shared), claim }),
            Ok(Ok(None)) => {}
            Ok(Err(error)) => tracing::warn!(%error, "a place to work could not be asked for"),
            Err(_) => return None,
        }
        tokio::time::sleep(PLACE_WAIT).await;
    }
}

pub fn watch(shared: &Arc<Shared>) -> Result<()> {
    let Some(servers) = shared.config.servers.clone() else { return Ok(()) };
    let (sender, receiver) = mpsc::unbounded_channel();
    let listener = shared.store.listen_items(Arc::new(move |changed| {
        let _ = sender.send(changed);
    }))?;
    if let Some(listener) = listener {
        let _ = shared.ownership.listener.set(listener);
    }
    for standing in shared.store.versions_after(0)? {
        shared.ownership.newest.fetch_max(standing.seq, Ordering::Relaxed);
        if !standing.ended {
            shared.ownership.know(&standing.item, standing.version);
        }
    }
    let (renewing, renews) = (Arc::clone(shared), servers.clone());
    shared.spawn(async move { renew(renewing, renews).await });
    let (hearing, scans) = (Arc::clone(shared), servers);
    shared.spawn(async move { hear(hearing, scans, receiver).await });
    Ok(())
}

async fn renew(shared: Arc<Shared>, servers: sync::Servers) {
    let mut since = Instant::now();
    loop {
        tokio::time::sleep(servers.renew).await;
        let before: Vec<Owned> = shared.ownership.owned().values().cloned().collect();
        let (store, renewer, asked) = (Arc::clone(&shared.store), servers.clone(), Instant::now());
        let asking =
            tokio::task::spawn_blocking(move || store.renew_claims(&renewer.holder, renewer.milliseconds()));
        let left = servers.hold.saturating_sub(since.elapsed()).max(Duration::from_millis(50));
        match tokio::time::timeout(left, asking).await {
            Ok(Ok(Ok(standing))) => {
                since = asked;
                shared.ownership.renewed(&before, &standing);
            }
            Ok(Ok(Err(error))) => tracing::warn!(%error, "the claims of this server could not be renewed"),
            Ok(Err(_)) | Err(_) => tracing::warn!("the claims of this server could not be renewed in time"),
        }
        if since.elapsed() + servers.renew >= servers.hold {
            shared.ownership.renewed(&before, &[]);
        }
    }
}

async fn hear(
    shared: Arc<Shared>,
    servers: sync::Servers,
    mut receiver: mpsc::UnboundedReceiver<Changed>,
) {
    let mut scans = tokio::time::interval(servers.scan);
    scans.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut open = true;
    let mut round = 0_u64;
    loop {
        let mut changed = Vec::new();
        let scan = tokio::select! {
            heard = receiver.recv(), if open => {
                match heard {
                    Some(heard) => changed.push(heard),
                    None => open = false,
                }
                false
            }
            _ = scans.tick() => true,
        };
        while let Ok(heard) = receiver.try_recv() {
            changed.push(heard);
        }
        let again = scan || changed.contains(&Changed::Again);
        round += u64::from(scan);
        let worker = Arc::clone(&shared);
        let done = tokio::task::spawn_blocking(move || {
            told(&worker, changed);
            if again && let Err(error) = scanned(&worker) {
                tracing::warn!(%error, "the items of the other servers could not be read");
            }
            if scan && round.is_multiple_of(FORGET_EVERY) {
                let _ = worker.store.forget_claims(ITEM, FORGOTTEN);
                let _ = worker.store.forget_claims(WORK, FORGOTTEN);
            }
        });
        let _ = done.await;
    }
}

fn told(shared: &Arc<Shared>, changed: Vec<Changed>) {
    let mut latest: HashMap<ItemId, u64> = HashMap::new();
    for change in changed {
        if let Changed::Item(Change { item, version }) = change {
            let at = latest.entry(item).or_default();
            *at = version.max(*at);
        }
    }
    for (item, version) in latest {
        let news = shared.ownership.known().get(&item).is_none_or(|known| *known < version);
        if news {
            heard(shared, &item);
        }
    }
}

fn scanned(shared: &Arc<Shared>) -> Result<()> {
    let known: HashMap<ItemId, u64> = shared.ownership.known().clone();
    let standing = shared.store.versions_after(shared.ownership.newest.load(Ordering::Relaxed))?;
    for found in &standing {
        shared.ownership.newest.fetch_max(found.seq, Ordering::Relaxed);
        if known.get(&found.item).is_none_or(|known| *known < found.version) {
            heard(shared, &found.item);
        }
    }
    let active: BTreeSet<ItemId> =
        standing.into_iter().filter(|found| !found.ended).map(|found| found.item).collect();
    for (item, version) in known.iter().filter(|(item, _)| !active.contains(*item)) {
        let now = shared.store.version_of(item)?;
        if now != Some(*version) {
            heard(shared, item);
        }
        if !shared.running(item) {
            shared.ownership.known().remove(item);
        }
    }
    shared.notices.hurry();
    if !shared.config.focused {
        crate::capacity::announce(shared)?;
        adopt(shared, active.into_iter())?;
    }
    Ok(())
}

fn adopt(shared: &Arc<Shared>, active: impl Iterator<Item = ItemId>) -> Result<()> {
    let idle: Vec<ItemId> = active.filter(|item| !shared.running(item)).collect();
    if idle.is_empty() || shared.ownership.closed() {
        return Ok(());
    }
    let live = shared.store.live_claims(ITEM)?;
    let orphans: Vec<ItemId> = idle.into_iter().filter(|item| !live.contains(&format!("{ITEM}{item}"))).collect();
    if orphans.is_empty() {
        shared.capacity.no_orphans();
        return Ok(());
    }
    for item in crate::capacity::adopted(shared, orphans)? {
        crate::runner::ensure(shared, &item);
        if !shared.running(&item) {
            shared.capacity.arrived(&item);
        }
    }
    Ok(())
}

fn heard(shared: &Arc<Shared>, item: &ItemId) {
    let state = match shared.store.item(item) {
        Ok(Some(state)) => state,
        Ok(None) => {
            shared.emit(OrchestratorEvent::ItemChanged { item: item.clone(), version: 0 });
            return;
        }
        Err(error) => {
            tracing::warn!(%error, %item, "an item changed by another server could not be read");
            return;
        }
    };
    shared.ownership.know(item, state.version);
    crate::asks::refresh(shared, &state);
    shared.wake(item, Wake::Poke);
    shared.emit(OrchestratorEvent::ItemChanged { item: item.clone(), version: state.version });
    if state.is_ended() {
        ended(shared, &state);
    }
    shared.notices.hurry();
    crate::delivery::hurried(shared, &state);
}

fn ended(shared: &Arc<Shared>, state: &WorkItem) {
    if let Some(parent) = &state.parent {
        shared.wake(parent, Wake::Poke);
    }
    shared.emit(OrchestratorEvent::ItemEnded { item: state.id.clone() });
}
