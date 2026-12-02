#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::Arc;
use std::time::Duration;

use database::{Database, Target};
use serde_json::json;
use store::Store;
use support::{DESK_CONNECTION, Fake, Harness, TICKET, config, event, harness_on, standard_item};
use sync::{Servers, Synchronizer};

const STATUS: &str = "desk.status.changed";

struct Place {
    folder: tempfile::TempDir,
    postgres: Option<(String, String)>,
}

impl Place {
    fn files() -> Place {
        Place { folder: tempfile::tempdir().unwrap(), postgres: None }
    }

    fn postgres() -> Option<Place> {
        let admin = std::env::var("DATABASE_TEST_URL").ok().filter(|url| !url.trim().is_empty())?;
        let folder = tempfile::tempdir().unwrap();
        let name = folder.path().file_name().unwrap().to_string_lossy().to_lowercase();
        let kept: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        let schema = format!("sync_{}_{kept}", std::process::id());
        run(&admin, &format!("CREATE SCHEMA {schema}"));
        Some(Place { folder, postgres: Some((admin, schema)) })
    }

    fn store(&self) -> Arc<Store> {
        let Some((admin, schema)) = &self.postgres else {
            return Arc::new(Store::open(&self.folder.path().join("app.db"), 0).unwrap());
        };
        let joint = if admin.contains('?') { '&' } else { '?' };
        Arc::new(
            Store::with_database(connected(&format!("{admin}{joint}options=-csearch_path%3D{schema}")), 0).unwrap(),
        )
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some((admin, schema)) = &self.postgres {
            run(admin, &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"));
        }
    }
}

fn connected(url: &str) -> Database {
    Database::postgres(&Target { url: url.to_owned(), ca_file: String::new() }).unwrap()
}

fn run(admin: &str, sql: &str) {
    connected(admin).write(|conn| conn.batch(sql)).unwrap();
}

fn servers(holder: &str, hold: u64) -> Servers {
    Servers {
        holder: holder.to_owned(),
        hold: Duration::from_millis(hold),
        renew: Duration::from_millis(100),
        scan: Duration::from_millis(100),
    }
}

async fn server(place: &Place, fake: &'static Fake, holder: &str, hold: u64) -> Harness {
    let mut harness = harness_on(place.store(), fake).await;
    let sync = Synchronizer::new(
        harness.store.clone(),
        harness.sync.connectors().clone(),
        harness.sink.clone(),
        harness.view.clone(),
        Arc::clone(harness.sync.circuits()),
        config(),
    );
    harness.sync = sync.among(Some(servers(holder, hold)));
    harness
}

fn polls(fake: &Fake) -> usize {
    fake.world().cursors.len()
}

async fn one_server_polls_each_connection_and_another_takes_over(place: Place) {
    let fake = Fake::leaked();
    let (one, two) = (server(&place, fake, "one", 4_000).await, server(&place, fake, "two", 4_000).await);
    standard_item(&one, "i1");
    one.sink.trigger_on(STATUS);
    two.sink.trigger_on(STATUS);
    let happened = event("e1", DESK_CONNECTION, STATUS, "K-1", json!({"to": "Done"}), 10);
    one.queue(Ok(vec![happened.clone()]));
    one.queue(Ok(vec![happened]));
    let (first, second) = tokio::join!(one.sync.tick(), two.sync.tick());
    first.unwrap();
    second.unwrap();
    assert_eq!(polls(fake), 2, "each of the two connections was polled once");
    assert_eq!(one.sink.triggered().len() + two.sink.triggered().len(), 1, "the event started its work once");
    tokio::time::sleep(Duration::from_millis(4_300)).await;
    one.sync.hurry();
    one.sync.tick().await.unwrap();
    two.sync.hurry();
    two.sync.tick().await.unwrap();
    let before = polls(fake);
    assert_eq!(before, 4, "while one holds the claims the other does not poll");
    tokio::time::sleep(Duration::from_millis(4_300)).await;
    two.sync.hurry();
    two.sync.tick().await.unwrap();
    assert_eq!(polls(fake), before + 2, "the claims lapsed, so the other server polls");
}

async fn one_server_reconciles(place: Place) {
    let fake = Fake::leaked();
    let (one, two) = (server(&place, fake, "one", 60_000).await, server(&place, fake, "two", 60_000).await);
    standard_item(&one, "i1");
    let (first, second) = tokio::join!(one.sync.tick(), two.sync.tick());
    let ran = [first.unwrap().0, second.unwrap().0].iter().filter(|report| report.reconciled.is_some()).count();
    assert_eq!(ran, 1);
    let read = fake.world().calls.iter().filter(|(action, _, _)| action == TICKET).count();
    assert_eq!(read, 1, "the ticket was read by one of them");
}

async fn an_event_met_again_after_a_failure_is_marked_one_by_one(place: Place) {
    let fake = Fake::leaked();
    let one = server(&place, fake, "one", 60_000).await;
    one.sink.trigger_on(STATUS);
    let made = |id: &str| event(id, DESK_CONNECTION, STATUS, "K-1", json!({"to": "Done"}), 10);
    *one.sink.refuse.lock().unwrap() = Some("e2".into());
    one.queue(Ok(vec![made("e1"), made("e2")]));
    assert!(one.sync.poll_now(DESK_CONNECTION).await.is_err());
    assert!(one.store.was_seen(DESK_CONNECTION, "e1").unwrap());
    assert!(!one.store.was_seen(DESK_CONNECTION, "e2").unwrap());
    assert_eq!(one.store.cursor(DESK_CONNECTION).unwrap(), None);
}

macro_rules! scenarios {
    ($($name:ident),+ $(,)?) => {
        mod on_files {
            $(
                #[tokio::test]
                async fn $name() {
                    super::$name(super::Place::files()).await;
                }
            )+
        }

        mod on_postgres {
            $(
                #[tokio::test]
                #[ignore = "runs against the PostgreSQL named by DATABASE_TEST_URL"]
                async fn $name() {
                    if let Some(place) = super::Place::postgres() {
                        super::$name(place).await;
                    }
                }
            )+
        }
    };
}

scenarios!(
    one_server_polls_each_connection_and_another_takes_over,
    one_server_reconciles,
    an_event_met_again_after_a_failure_is_marked_one_by_one,
);
