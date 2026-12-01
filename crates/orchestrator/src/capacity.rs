use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use domain::workflow::ItemId;
use serde_json::{Value, json};
use store::{Queued, ServerRow};

use crate::api::Orchestrator;
use crate::error::Result;
use crate::events::OrchestratorEvent;
use crate::shared::Shared;

const LOAD: &str = "load";
const MOST_PATIENCE: u32 = 2;
const SCANS: u32 = 2;

pub type Occupied = Arc<dyn Fn() -> usize + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    pub work: usize,
    pub capacity: usize,
}

impl Load {
    pub fn room(self) -> usize {
        if self.capacity == 0 { usize::MAX } else { self.capacity.saturating_sub(self.work) }
    }

    fn lighter_than(self, other: Load) -> bool {
        if self.capacity == 0 || other.capacity == 0 {
            return self.work < other.work;
        }
        self.work * other.capacity < other.work * self.capacity
    }

    fn body(self) -> String {
        json!({ "work": self.work, "capacity": self.capacity }).to_string()
    }

    fn read(body: &str) -> Option<Load> {
        let body: Value = serde_json::from_str(body).ok()?;
        let number = |name: &str| usize::try_from(body[name].as_u64()?).ok();
        Some(Load { work: number("work")?, capacity: number("capacity")? })
    }
}

#[derive(Default)]
pub struct Capacity {
    seats: Mutex<usize>,
    occupied: OnceLock<Occupied>,
    headed: Mutex<BTreeSet<ItemId>>,
    orphans: Mutex<HashMap<ItemId, Instant>>,
}

impl std::fmt::Debug for Capacity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Capacity").field("seats", &self.seats).finish_non_exhaustive()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
pub struct Seat {
    shared: Arc<Shared>,
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut seats = locked(&self.shared.capacity.seats);
        *seats = seats.saturating_sub(1);
    }
}

impl Capacity {
    fn others(&self) -> usize {
        self.occupied.get().map_or(0, |occupied| occupied())
    }

    pub fn no_orphans(&self) {
        locked(&self.orphans).clear();
    }

    pub fn arrived(&self, item: &ItemId) {
        locked(&self.headed).remove(item);
    }
}

pub fn seat(shared: &Arc<Shared>, goes_on: bool) -> Option<Seat> {
    let capacity = if goes_on { 0 } else { shared.config.capacity };
    let others = if capacity == 0 { 0 } else { shared.capacity.others() };
    let mut seats = locked(&shared.capacity.seats);
    if capacity > 0 && *seats + others >= capacity {
        return None;
    }
    *seats += 1;
    Some(Seat { shared: Arc::clone(shared) })
}

pub fn load(shared: &Shared) -> Load {
    let working = *locked(&shared.capacity.seats) + locked(&shared.capacity.headed).len();
    Load { work: working + shared.capacity.others(), capacity: shared.config.capacity }
}

pub fn announce(shared: &Shared) -> Result<()> {
    let Some(servers) = shared.config.servers.as_ref().filter(|_| !shared.config.focused) else { return Ok(()) };
    if shared.ownership.closed() || shared.token.is_cancelled() {
        return Ok(());
    }
    let row = ServerRow { id: servers.holder.clone(), holder: servers.holder.clone(), body: load(shared).body() };
    Ok(shared.store.put_server_row(LOAD, &row, servers.milliseconds())?)
}

pub fn withdraw(shared: &Shared) {
    let Some(servers) = &shared.config.servers else { return };
    if let Err(error) = shared.store.remove_server_row(LOAD, &servers.holder, &servers.holder) {
        tracing::warn!(%error, "the load of this server was not withdrawn; it lapses by itself");
    }
}

fn loads_of_others(shared: &Shared) -> Result<Vec<Load>> {
    let mine = shared.config.servers.as_ref().map(|servers| servers.holder.as_str());
    let rows = shared.store.server_rows(LOAD)?;
    Ok(rows.iter().filter(|row| Some(row.id.as_str()) != mine).filter_map(|row| Load::read(&row.body)).collect())
}

struct Orphan {
    item: ItemId,
    queued: bool,
    waited: Duration,
}

fn chosen(orphans: Vec<Orphan>, me: Load, others: &[Load], scan: Duration) -> Vec<(ItemId, bool)> {
    let lighter = u32::try_from(others.iter().filter(|other| other.lighter_than(me)).count()).unwrap_or(MOST_PATIENCE);
    let patience = scan.saturating_mul(lighter.min(MOST_PATIENCE) * SCANS);
    let share = orphans.len().div_ceil(others.len() + 1);
    let elsewhere = others.iter().any(|other| other.room() > 0);
    let mut room = me.room();
    let mut taken = Vec::new();
    for orphan in orphans.into_iter().filter(|orphan| orphan.waited >= patience) {
        let fits = room > 0 || (!orphan.queued && !elsewhere);
        if taken.len() >= share {
            break;
        }
        if fits {
            room = room.saturating_sub(1);
            taken.push((orphan.item, orphan.queued));
        }
    }
    taken
}

pub fn adopted(shared: &Shared, idle: Vec<ItemId>) -> Result<Vec<ItemId>> {
    let waiting: HashMap<ItemId, i64> =
        shared.store.queued_items()?.into_iter().map(|queued| (queued.item, queued.waited_ms)).collect();
    let now = Instant::now();
    let mut seen = locked(&shared.capacity.orphans);
    seen.retain(|item, _| idle.contains(item));
    let mut orphans: Vec<Orphan> = idle
        .into_iter()
        .map(|item| {
            let since = *seen.entry(item.clone()).or_insert(now);
            Orphan { queued: waiting.contains_key(&item), waited: now.duration_since(since), item }
        })
        .collect();
    drop(seen);
    orphans.sort_by_key(|orphan| std::cmp::Reverse(waiting.get(&orphan.item).copied().unwrap_or(0)));
    let scan = shared.config.servers.as_ref().map_or(Duration::ZERO, |servers| servers.scan);
    let taken = chosen(orphans, load(shared), &loads_of_others(shared)?, scan);
    locked(&shared.capacity.orphans).retain(|item, _| taken.iter().all(|(took, _)| took != item));
    let mut headed = locked(&shared.capacity.headed);
    headed.extend(taken.iter().filter(|(_, queued)| *queued).map(|(item, _)| item.clone()));
    Ok(taken.into_iter().map(|(item, _)| item).collect())
}

pub fn queue(shared: &Shared, item: &ItemId) -> Result<()> {
    shared.store.queue_item(item)?;
    let version = shared.store.version_of(item)?.unwrap_or(0);
    shared.emit(OrchestratorEvent::ItemChanged { item: item.clone(), version });
    Ok(())
}

pub fn begun(shared: &Arc<Shared>, item: &ItemId) -> Result<()> {
    if shared.config.servers.is_some() && full(shared) {
        return queue(shared, item);
    }
    crate::runner::ensure(shared, item);
    Ok(())
}

fn full(shared: &Shared) -> bool {
    shared.config.capacity > 0 && load(shared).room() == 0
}

impl Orchestrator {
    pub fn occupied_by(&self, occupied: Occupied) {
        let _ = self.shared.capacity.occupied.set(occupied);
    }

    pub fn load(&self) -> Load {
        load(&self.shared)
    }

    pub fn full(&self) -> bool {
        full(&self.shared)
    }

    pub fn servers(&self) -> Result<usize> {
        let own = usize::from(!self.shared.ownership.closed());
        let rows = if self.shared.config.servers.is_some() { loads_of_others(&self.shared)?.len() } else { 0 };
        Ok(rows + own)
    }

    pub fn queued(&self) -> Result<Vec<Queued>> {
        Ok(if self.shared.config.servers.is_some() { self.shared.store.queued_items()? } else { Vec::new() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCAN: Duration = Duration::from_secs(1);

    fn orphans(count: usize, queued: bool, waited: u64) -> Vec<Orphan> {
        (0..count)
            .map(|at| Orphan { item: ItemId::from(format!("i{at}")), queued, waited: Duration::from_secs(waited) })
            .collect()
    }

    fn of(work: usize, capacity: usize) -> Load {
        Load { work, capacity }
    }

    #[test]
    fn the_lighter_server_takes_first_and_the_busier_one_only_after_a_while() {
        let take = |me, others: &[Load], waited| chosen(orphans(2, true, waited), me, others, SCAN).len();
        assert_eq!(take(of(0, 4), &[of(3, 4)], 0), 1, "its share at once");
        assert_eq!(take(of(3, 4), &[of(0, 4)], 0), 0);
        assert_eq!(take(of(3, 4), &[of(0, 4)], 2), 1, "nobody took it");
        assert_eq!(take(of(0, 0), &[], 0), 2, "alone it takes all");
        assert!(of(2, 8).lighter_than(of(2, 4)), "the bigger server is the lighter one");
    }

    #[test]
    fn a_full_server_leaves_what_waits_in_the_queue_and_takes_the_rest_only_when_all_are_full() {
        let full = of(4, 4);
        assert!(chosen(orphans(1, true, 60), full, &[full], SCAN).is_empty());
        assert!(chosen(orphans(1, false, 60), full, &[of(1, 4)], SCAN).is_empty());
        assert_eq!(chosen(orphans(1, false, 60), full, &[full], SCAN).len(), 1);
        assert_eq!(chosen(orphans(9, true, 60), of(1, 4), &[], SCAN).len(), 3, "no more than it has room for");
    }

    #[test]
    fn what_a_server_says_of_its_load_is_read_by_the_others() {
        assert_eq!(Load::read(&of(3, 8).body()), Some(of(3, 8)));
        assert_eq!(Load::read("{}"), None);
    }
}
