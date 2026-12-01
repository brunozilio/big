use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use connectors::limiter::Holds;
use domain::connection::ConnectionId;
use store::{ServerRow, Store};
use sync::{ConnectionState, Shelf};

const WAIT: &str = "connector-wait";
const HEALTH: &str = "connection-health";
const HEALTH_MS: i64 = 86_400_000;

#[derive(Debug)]
pub struct StoredHolds(pub Arc<Store>);

impl Holds for StoredHolds {
    fn hold(&self, connection: &ConnectionId, wait: Duration) {
        let row = ServerRow { id: connection.as_str().to_owned(), holder: String::new(), body: String::new() };
        let milliseconds = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX / 4);
        if let Err(error) = self.0.put_server_row_longer(WAIT, &row, milliseconds) {
            tracing::warn!(%error, connection = %connection, "the other servers do not know this connection asked to wait");
        }
    }

    fn left(&self, connection: &ConnectionId) -> Option<Duration> {
        let left = self.0.server_row_left(WAIT, connection.as_str());
        let left = left.inspect_err(|error| tracing::warn!(%error, "whether a connection waits could not be read"));
        left.ok().flatten().and_then(|left| u64::try_from(left).ok()).map(Duration::from_millis)
    }
}

#[derive(Debug)]
pub struct StoredHealth(pub Arc<Store>);

impl Shelf for StoredHealth {
    fn all(&self) -> Option<BTreeMap<ConnectionId, ConnectionState>> {
        let rows = self.0.server_rows(HEALTH);
        let rows = rows.inspect_err(|error| tracing::warn!(%error, "the health of the connections could not be read")).ok()?;
        let read = |row: ServerRow| Some((ConnectionId::from(row.id.as_str()), serde_json::from_str(&row.body).ok()?));
        Some(rows.into_iter().filter_map(read).collect())
    }

    fn keep(&self, connection: &ConnectionId, state: Option<&ConnectionState>) {
        let id = connection.as_str().to_owned();
        let kept = match state.and_then(|state| serde_json::to_string(state).ok()) {
            Some(body) => self.0.put_server_row(HEALTH, &ServerRow { id, holder: String::new(), body }, HEALTH_MS),
            None => self.0.remove_server_row(HEALTH, &id, ""),
        };
        if let Err(error) = kept {
            tracing::warn!(%error, connection = %connection, "the health of a connection could not be kept");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_and_the_health_of_a_connection_are_seen_by_the_other_server() {
        for place in [Some(crate::two_servers::sqlite())].into_iter().flatten() {
            seen_by_the_other(&place);
        }
    }

    #[test]
    #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
    fn a_wait_and_the_health_of_a_connection_are_seen_by_the_other_server_on_postgres() {
        let Some(place) = crate::two_servers::postgres() else { return };
        seen_by_the_other(&place);
    }

    fn seen_by_the_other(place: &crate::two_servers::Place) {
        let [one, two] = [0, 1].map(|at| Arc::clone(&place.servers[at]));
        let id = ConnectionId::from("c");
        assert_eq!(StoredHolds(Arc::clone(&two)).left(&id), None);
        StoredHolds(Arc::clone(&one)).hold(&id, Duration::from_secs(60));
        StoredHolds(Arc::clone(&one)).hold(&id, Duration::from_secs(5));
        assert!(StoredHolds(Arc::clone(&two)).left(&id).is_some_and(|left| left > Duration::from_secs(50)));
        let failing = ConnectionState::Failing { attempt: 2, reason: "x".into() };
        StoredHealth(Arc::clone(&one)).keep(&id, Some(&failing));
        assert_eq!(StoredHealth(Arc::clone(&two)).all(), Some(BTreeMap::from([(id.clone(), failing)])));
        StoredHealth(two).keep(&id, None);
        assert_eq!(StoredHealth(one).all(), Some(BTreeMap::new()));
    }
}
