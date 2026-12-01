use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use store::WorkPlace;
use tokio::task::JoinHandle;

use super::spec::{Make, Open, Spec};
use super::{CLAIM, aside, enter, linked, locked, names, saved};
use crate::shared::Shared;

const FIRST: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_secs(1);
const COST: u32 = 4;

#[derive(Debug)]
struct Pace {
    due: Instant,
    step: Duration,
    going: Option<JoinHandle<Duration>>,
}

impl Pace {
    fn first(every: Duration) -> Pace {
        let step = FIRST.min(every);
        Pace { due: Instant::now() + step, step, going: None }
    }

    fn saved(&mut self, took: Duration, every: Duration) {
        self.step = self.step.saturating_mul(2).min(every);
        self.due = Instant::now() + self.step.max(took.saturating_mul(COST).min(every));
    }
}

pub async fn going(shared: Arc<Shared>, every: Option<Duration>) {
    if !shared.config.focused {
        let booting = Arc::clone(&shared);
        let _ = tokio::task::spawn_blocking(move || found(&booting)).await;
    }
    let Some(every) = every else { return };
    let mut paces: HashMap<String, Pace> = HashMap::new();
    let mut again: Option<JoinHandle<()>> = None;
    let mut retried: Option<Instant> = None;
    loop {
        tokio::time::sleep((every / 2).clamp(Duration::from_millis(20), TICK)).await;
        let names = shared.places.names();
        paces.retain(|name, pace| names.contains(name) || pace.going.is_some());
        for name in names {
            paces.entry(name).or_insert_with(|| Pace::first(every));
        }
        for (name, pace) in &mut paces {
            if pace.going.as_ref().is_some_and(JoinHandle::is_finished)
                && let Some(done) = pace.going.take()
            {
                pace.saved(done.await.unwrap_or_default(), every);
            }
            if pace.going.is_none() && pace.due <= Instant::now() {
                pace.going = Some(tokio::spawn(timed(Arc::clone(&shared), name.clone())));
            }
        }
        if retried.is_none_or(|at| at.elapsed() >= every) && again.as_ref().is_none_or(JoinHandle::is_finished) {
            retried = Some(Instant::now());
            again = Some(tokio::spawn(retrying(Arc::clone(&shared))));
        }
    }
}

async fn timed(shared: Arc<Shared>, name: String) -> Duration {
    let started = Instant::now();
    saved_in(shared, name).await;
    started.elapsed()
}

pub async fn saved_in(shared: Arc<Shared>, claim: String) {
    let Some(name) = claim.strip_prefix(CLAIM) else { return };
    let Ok(mut slot) = shared.places.slot(name).try_lock_owned() else { return };
    let Some(open) = slot.take() else { return };
    let spec = standing_spec(&shared, &open);
    let (open, _) = saved(&shared, open, &spec).await;
    *slot = Some(open);
}

fn standing(shared: &Shared, row: &WorkPlace, path: std::path::PathBuf) -> Spec {
    Spec {
        name: row.place.clone(),
        path,
        owner: row.owner.clone(),
        item: row.item.clone(),
        repository: row.work.repository.clone(),
        make: Make::Standing,
        language: shared.store.language().unwrap_or_default(),
        wait: Duration::ZERO,
    }
}

fn standing_spec(shared: &Shared, open: &Open) -> Spec {
    standing(shared, &open.row, open.path.clone())
}

fn found(shared: &Shared) {
    let (Ok(rows), Ok(disk)) = (shared.store.work_places(), names::disk(&shared.config.data)) else { return };
    for row in rows {
        let folder = names::path(&shared.config.data, &row.place);
        if !folder.is_dir() || shared.places.holds(&row.place) {
            continue;
        }
        if row.disk != disk {
            if aside::own(&row.place) {
                locked(&shared.places.behind).insert(row.place);
            }
            continue;
        }
        let repository = match &row.work.repository {
            Some(_) => None,
            None => linked::repository_of(shared, &folder, &row.owner),
        };
        if let Some(repository) = repository
            && let Err(error) = shared.store.keep_place_repository(&row.place, &repository)
        {
            tracing::warn!(%error, "the repository of a folder could not be recorded");
        }
        if row.work.unsaved.is_some() || row.work.open {
            let spec = standing(shared, &row, folder);
            locked(&shared.places.unsaved).insert(row.place, spec);
        }
    }
    aside::behind(shared);
}

async fn retrying(shared: Arc<Shared>) {
    let waiting: Vec<Spec> = locked(&shared.places.unsaved).values().cloned().collect();
    for spec in waiting {
        if shared.places.holds(&spec.name) {
            continue;
        }
        let (asking, name) = (Arc::clone(&shared), spec.name.clone());
        let ours = tokio::task::spawn_blocking(move || {
            let disk = names::disk(&asking.config.data).ok()?;
            let row = asking.store.work_place(&name).ok()?;
            Some(row.is_some_and(|row| row.disk == disk))
        });
        match ours.await.ok().flatten() {
            Some(true) => {}
            Some(false) => {
                locked(&shared.places.unsaved).remove(&spec.name);
                locked(&shared.places.behind).insert(spec.name);
                continue;
            }
            None => continue,
        }
        let spec = Spec { make: Make::Standing, wait: Duration::ZERO, ..spec };
        if let Ok(entered) = enter(&shared, spec).await {
            entered.settle().await;
        }
    }
    let setting = Arc::clone(&shared);
    let _ = tokio::task::spawn_blocking(move || aside::behind(&setting)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_save_never_waits_more_than_the_declared_time_for_the_next() {
        let every = Duration::from_secs(120);
        let mut pace = Pace::first(every);
        assert_eq!(pace.step, FIRST, "the first one comes early");
        pace.saved(Duration::from_secs(300), every);
        assert!(pace.due <= Instant::now() + every);
        for _ in 0..20 {
            pace.saved(Duration::from_millis(1), every);
        }
        assert_eq!(pace.step, every);
    }
}
