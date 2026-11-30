use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use connectors::calendar::CAPABILITY;
use domain::calendar::Calendar;
use domain::connection::{Capability, Connection, ConnectionId, ProviderKey};
use jiff::Zoned;
use jiff::civil::Date;
use serde_json::Value;
use store::ConnectionRecord;

use crate::shared::Shared;

const RETRY: Duration = Duration::from_secs(300);
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default)]
pub struct Calendars {
    by_owner: HashMap<String, Vec<Calendar>>,
}

impl Calendars {
    pub fn of(by_owner: impl IntoIterator<Item = (String, Vec<Calendar>)>) -> Calendars {
        Calendars { by_owner: by_owner.into_iter().collect() }
    }

    pub fn business_day(&self, owner: &str, day: Date) -> Option<bool> {
        let held = self.by_owner.get(owner)?;
        if held.is_empty() {
            return Some(Calendar::default().is_business_day(day));
        }
        Some(held.iter().all(|calendar| calendar.is_business_day(day)))
    }
}

#[derive(Debug, Clone)]
pub struct Bound {
    connection: Connection,
    settings: Value,
}

#[derive(Debug, Default)]
pub struct Kept {
    read: HashMap<String, (Calendar, Instant)>,
    failed: HashMap<String, Instant>,
    bare: BTreeSet<String>,
}

pub fn refresh_every() -> Duration {
    let minutes = brand::workflow::SCHEDULE_CALENDAR_REFRESH_MINUTES.get().trim().parse::<u64>().unwrap_or(720).max(1);
    Duration::from_secs(minutes * 60)
}

fn span(now: &Zoned) -> (String, String) {
    let year = now.year();
    (format!("{}-12-31", year - 1), format!("{}-12-31", year + 1))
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

fn bound(shared: &Shared, owner: &str) -> store::Result<Vec<Bound>> {
    let capability = Capability::from(CAPABILITY);
    let tells = |provider: &ProviderKey| {
        let found = shared.config.connectors.descriptor(provider);
        found.is_ok_and(|descriptor| descriptor.action(connectors::calendar::HOLIDAYS).is_some())
    };
    let records = shared.store.connections_of(owner)?;
    let held = records.iter().map(|record| Bound { connection: connection_of(record), settings: record.settings.clone() });
    Ok(held.filter(|found| found.connection.offers(&capability) && tells(&found.connection.provider)).collect())
}

async fn reached(shared: &Arc<Shared>, owners: BTreeSet<String>) -> BTreeMap<String, Vec<Bound>> {
    let shared = Arc::clone(shared);
    let read = move || {
        let mut found = BTreeMap::new();
        for owner in owners {
            match bound(&shared, &owner) {
                Ok(held) => {
                    found.insert(owner, held);
                }
                Err(error) => tracing::warn!(owner, %error, "the calendars of a schedule's owner could not be listed"),
            }
        }
        found
    };
    tokio::task::spawn_blocking(read).await.unwrap_or_default()
}

async fn fetched(shared: &Shared, bound: &Bound, now: &Zoned) -> Option<Calendar> {
    let (from, to) = span(now);
    let asked = shared.config.connectors.holidays(&bound.connection, &bound.settings, &from, &to);
    let connection = bound.connection.id.as_str();
    match tokio::time::timeout(PATIENCE, asked).await {
        Ok(Ok(calendar)) => Some(calendar),
        Ok(Err(error)) => {
            tracing::warn!(connection, %error, "a holiday calendar could not be read; schedules of business days wait for it");
            None
        }
        Err(_) => {
            tracing::warn!(connection, "a holiday calendar did not answer in time; schedules of business days wait for it");
            None
        }
    }
}

impl Kept {
    pub async fn refreshed(&mut self, shared: &Arc<Shared>, owners: BTreeSet<String>, now: &Zoned) -> Calendars {
        let reached = reached(shared, owners).await;
        self.refreshed_by(reached, Instant::now(), |bound| {
            let (shared, now) = (Arc::clone(shared), now.clone());
            async move { fetched(&shared, &bound, &now).await }
        })
        .await
    }

    async fn refreshed_by<F, Fut>(&mut self, reached: BTreeMap<String, Vec<Bound>>, at: Instant, mut fetch: F) -> Calendars
    where
        F: FnMut(Bound) -> Fut,
        Fut: Future<Output = Option<Calendar>>,
    {
        let every = refresh_every();
        for bound in reached.values().flatten() {
            let id = bound.connection.id.as_str().to_owned();
            let fresh = self.read.get(&id).is_some_and(|(_, read)| at.saturating_duration_since(*read) < every);
            let resting = self.failed.get(&id).is_some_and(|failed| at.saturating_duration_since(*failed) < RETRY);
            if fresh || resting {
                continue;
            }
            match fetch(bound.clone()).await {
                Some(calendar) => {
                    self.failed.remove(&id);
                    self.read.insert(id, (calendar, at));
                }
                None => {
                    self.failed.insert(id, at);
                }
            }
        }
        Calendars::of(reached.into_iter().filter_map(|(owner, held)| self.known(owner, &held)))
    }

    fn known(&mut self, owner: String, held: &[Bound]) -> Option<(String, Vec<Calendar>)> {
        if held.is_empty() && self.bare.insert(owner.clone()) {
            tracing::warn!(owner, "no calendar connector is connected: business days are Monday to Friday, without holidays");
        }
        if !held.is_empty() {
            self.bare.remove(&owner);
        }
        let read = held.iter().map(|bound| self.read.get(bound.connection.id.as_str()).map(|(found, _)| found.clone()));
        read.collect::<Option<Vec<Calendar>>>().map(|calendars| (owner, calendars))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use domain::calendar::Holiday;
    use jiff::civil::{Weekday, date};

    use super::*;

    fn holiday(day: Date) -> Calendar {
        Calendar::default().with([Holiday { date: day, name: "Rest".into() }])
    }

    fn held(ids: &[&str]) -> Vec<Bound> {
        let bound = |id: &&str| Bound {
            connection: Connection {
                id: ConnectionId::from(*id),
                provider: ProviderKey::from("days"),
                label: (*id).to_owned(),
                account: String::new(),
                capabilities: vec![Capability::from(CAPABILITY)],
            },
            settings: Value::Null,
        };
        ids.iter().map(bound).collect()
    }

    fn reached(ids: &[&str]) -> BTreeMap<String, Vec<Bound>> {
        BTreeMap::from([("ana".to_owned(), held(ids))])
    }

    #[test]
    fn a_day_is_a_business_day_only_when_every_calendar_says_so() {
        let friday = date(2026, 12, 25);
        let thursday = date(2026, 12, 24);
        let sunday_works = Calendar::new([Weekday::Friday, Weekday::Saturday]);
        let of = |held: Vec<Calendar>| Calendars::of([("ana".to_owned(), held)]);
        assert_eq!(of(vec![holiday(friday)]).business_day("ana", friday), Some(false));
        assert_eq!(of(vec![holiday(friday), holiday(thursday)]).business_day("ana", thursday), Some(false));
        assert_eq!(of(vec![sunday_works]).business_day("ana", date(2026, 12, 27)), Some(true));
        assert_eq!(of(Vec::new()).business_day("ana", friday), Some(true), "no calendar: Monday to Friday");
        assert_eq!(of(Vec::new()).business_day("ana", date(2026, 12, 26)), Some(false));
        assert_eq!(of(Vec::new()).business_day("bia", friday), None, "what could not be read is not known");
    }

    #[tokio::test]
    async fn a_failed_calendar_leaves_the_owner_unknown_rests_and_a_read_one_is_kept() {
        let mut kept = Kept::default();
        let friday = date(2026, 12, 25);
        let calls = Cell::new(0);
        let answers = Cell::new(false);
        let fetch = |_: Bound| {
            calls.set(calls.get() + 1);
            let answer = answers.get().then(|| holiday(friday));
            async move { answer }
        };
        let start = Instant::now();
        let minutes = |count: u64| start + Duration::from_secs(count * 60);
        assert_eq!(kept.refreshed_by(reached(&["one"]), start, fetch).await.business_day("ana", friday), None);
        assert_eq!(kept.refreshed_by(reached(&["one"]), minutes(1), fetch).await.business_day("ana", friday), None);
        assert_eq!(calls.get(), 1, "a failure rests for the retry interval");
        answers.set(true);
        let read = kept.refreshed_by(reached(&["one"]), minutes(6), fetch).await;
        assert_eq!((read.business_day("ana", friday), calls.get()), (Some(false), 2));
        kept.refreshed_by(reached(&["one"]), minutes(7), fetch).await;
        assert_eq!(calls.get(), 2, "a calendar read is kept until the refresh");
        answers.set(false);
        let later = minutes(6) + refresh_every();
        let stale = kept.refreshed_by(reached(&["one"]), later, fetch).await;
        assert_eq!(stale.business_day("ana", friday), Some(false), "a failed refresh keeps the last one");
        let half = kept.refreshed_by(reached(&["one", "two"]), later, fetch).await;
        assert_eq!(half.business_day("ana", friday), None, "one unread calendar is enough not to know");
        let none = kept.refreshed_by(reached(&[]), later, fetch).await;
        assert_eq!(none.business_day("ana", friday), Some(true));
    }
}
