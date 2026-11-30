use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::time::{Duration, Instant};

use connectors::calendar::CAPABILITY;
use domain::calendar::Calendar;
use domain::connection::{Capability, Connection, ConnectionId, ProviderKey};
use domain::routine::Routine;
use jiff::Zoned;
use store::ConnectionRecord;

use super::routines::{Calendars, calendar_of};
use crate::shared::Shared;

type Wanted = (String, String);

#[derive(Debug, Default)]
pub struct Kept {
    calendars: HashMap<Wanted, (Calendar, Instant)>,
    failed: HashMap<Wanted, Instant>,
}

const RETRY: Duration = Duration::from_secs(300);

pub fn refresh_every() -> Duration {
    let minutes = brand::routines::CALENDAR_REFRESH_MINUTES.trim().parse::<u64>().unwrap_or(720).max(1);
    Duration::from_secs(minutes * 60)
}

pub fn wanted(routines: &[Routine]) -> BTreeSet<Wanted> {
    let named = |routine: &Routine| calendar_of(routine).map(|name| (routine.target.person.clone(), name));
    routines.iter().filter_map(named).collect()
}

fn span(now: &Zoned) -> (String, String) {
    let year = now.year();
    (format!("{year}-01-01"), format!("{}-12-31", year + 1))
}

fn connection_of(record: &ConnectionRecord) -> Connection {
    Connection {
        id: ConnectionId::from(record.id.as_str()),
        provider: ProviderKey::from(record.provider.as_str()),
        label: record.label.clone(),
        account: record.account.clone().unwrap_or_default(),
        capabilities: record.capabilities.iter().map(|name| Capability::from(name.as_str())).collect(),
    }
}

fn bound(records: &[ConnectionRecord], name: &str) -> Option<(Connection, serde_json::Value)> {
    let capability = Capability::from(CAPABILITY);
    records
        .iter()
        .map(|record| (connection_of(record), record))
        .find(|(found, _)| (found.id.as_str() == name || found.provider.as_str() == name) && found.offers(&capability))
        .map(|(found, record)| (found, record.settings.clone()))
}

async fn fetched(shared: &Shared, (person, name): Wanted, now: Zoned) -> Option<Calendar> {
    let store = std::sync::Arc::clone(&shared.store);
    let records = tokio::task::spawn_blocking(move || store.connections_of(&person)).await.ok()?.ok()?;
    let found = bound(&records, &name);
    let key = found.as_ref().map_or_else(|| ProviderKey::from(name.as_str()), |(connection, _)| connection.provider.clone());
    let (from, to) = span(&now);
    let bound = found.as_ref().map(|(connection, settings)| (connection, settings));
    match shared.config.connectors.holidays(&key, bound, &from, &to).await {
        Ok(calendar) => Some(calendar),
        Err(error) => {
            tracing::warn!(calendar = name, %error, "the holiday calendar could not be read");
            None
        }
    }
}

impl Kept {
    pub async fn refreshed(&mut self, shared: &Shared, routines: &[Routine], now: &Zoned) -> Calendars {
        self.refreshed_by(wanted(routines), Instant::now(), |named| fetched(shared, named, now.clone())).await
    }

    pub async fn refreshed_by<F, Fut>(&mut self, names: BTreeSet<Wanted>, at: Instant, mut fetch: F) -> Calendars
    where
        F: FnMut(Wanted) -> Fut,
        Fut: Future<Output = Option<Calendar>>,
    {
        let every = refresh_every();
        for name in names {
            let fresh = self.calendars.get(&name).is_some_and(|(_, kept)| at.saturating_duration_since(*kept) < every);
            let resting = self.failed.get(&name).is_some_and(|failed| at.saturating_duration_since(*failed) < RETRY);
            if fresh || resting {
                continue;
            }
            match fetch(name.clone()).await {
                Some(calendar) => {
                    self.failed.remove(&name);
                    self.calendars.insert(name, (calendar, at));
                }
                None => {
                    self.failed.insert(name, at);
                }
            }
        }
        self.calendars.iter().map(|(name, (calendar, _))| (name.clone(), calendar.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use domain::calendar::Holiday;
    use jiff::civil::date;

    use super::*;

    fn feriados() -> Wanted {
        ("ana".to_owned(), "feriados".to_owned())
    }

    fn christmas() -> Calendar {
        Calendar::default().with([Holiday { date: date(2026, 12, 25), name: "Natal".into() }])
    }

    #[tokio::test]
    async fn a_failed_calendar_rests_before_a_new_try_and_a_read_one_is_kept_until_the_refresh() {
        let mut kept = Kept::default();
        let names = || BTreeSet::from([feriados()]);
        let calls = Cell::new(0);
        let answers = Cell::new(false);
        let fetch = |_: Wanted| {
            calls.set(calls.get() + 1);
            let answer = answers.get().then(christmas);
            async move { answer }
        };
        let start = Instant::now();
        let minutes = |count: u64| start + Duration::from_secs(count * 60);
        assert!(kept.refreshed_by(names(), start, fetch).await.is_empty());
        assert!(kept.refreshed_by(names(), minutes(1), fetch).await.is_empty());
        assert_eq!(calls.get(), 1, "a failure rests for the retry interval");
        answers.set(true);
        assert!(kept.refreshed_by(names(), minutes(6), fetch).await.contains_key(&feriados()));
        assert_eq!(calls.get(), 2);
        kept.refreshed_by(names(), minutes(7), fetch).await;
        assert_eq!(calls.get(), 2, "a calendar read is kept until the refresh");
        answers.set(false);
        let later = minutes(6) + refresh_every();
        assert!(kept.refreshed_by(names(), later, fetch).await.contains_key(&feriados()), "a failed refresh keeps the last one");
        assert_eq!(calls.get(), 3);
    }
}
