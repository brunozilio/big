use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use domain::connection::ConnectionId;
use serde::{Deserialize, Serialize};

const READ_EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionState {
    Healthy,
    Failing { attempt: u32, reason: String },
    NeedsReconnect { reason: String },
}

pub trait Shelf: Send + Sync + std::fmt::Debug {
    fn all(&self) -> Option<BTreeMap<ConnectionId, ConnectionState>>;
    fn keep(&self, connection: &ConnectionId, state: Option<&ConnectionState>);
}

#[derive(Debug, Default)]
pub struct Health {
    states: Mutex<BTreeMap<ConnectionId, ConnectionState>>,
    read: Mutex<Option<Instant>>,
    shelf: OnceLock<Arc<dyn Shelf>>,
}

impl Health {
    pub fn new() -> Health {
        Health::default()
    }

    pub fn share(&self, shelf: Arc<dyn Shelf>) {
        let _ = self.shelf.set(shelf);
    }

    fn fresh(&self) {
        let Some(shelf) = self.shelf.get() else { return };
        {
            let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
            if read.is_some_and(|at| at.elapsed() < READ_EVERY) {
                return;
            }
            *read = Some(Instant::now());
        }
        if let Some(all) = shelf.all() {
            *self.held() = all;
        }
    }

    fn keep(&self, connection: &ConnectionId, state: Option<ConnectionState>) {
        if let Some(shelf) = self.shelf.get() {
            shelf.keep(connection, state.as_ref());
        }
        match state {
            Some(state) => self.held().insert(connection.clone(), state),
            None => self.held().remove(connection),
        };
    }

    fn held(&self) -> std::sync::MutexGuard<'_, BTreeMap<ConnectionId, ConnectionState>> {
        self.states.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn state(&self, connection: &ConnectionId) -> ConnectionState {
        self.fresh();
        self.held().get(connection).cloned().unwrap_or(ConnectionState::Healthy)
    }

    pub fn all(&self) -> Vec<(ConnectionId, ConnectionState)> {
        self.fresh();
        self.held().iter().map(|(id, state)| (id.clone(), state.clone())).collect()
    }

    pub fn needs_reconnect(&self, connection: &ConnectionId) -> bool {
        matches!(self.state(connection), ConnectionState::NeedsReconnect { .. })
    }

    pub fn revoked(&self, connection: &ConnectionId, reason: &str) -> bool {
        let before = self.needs_reconnect(connection);
        self.keep(connection, Some(ConnectionState::NeedsReconnect { reason: reason.to_owned() }));
        !before
    }

    pub fn failing(&self, connection: &ConnectionId, reason: &str) -> u32 {
        let attempt = match self.state(connection) {
            ConnectionState::Failing { attempt, .. } => attempt.saturating_add(1),
            _ => 1,
        };
        self.keep(connection, Some(ConnectionState::Failing { attempt, reason: reason.to_owned() }));
        attempt
    }

    pub fn healthy(&self, connection: &ConnectionId) {
        if self.state(connection) != ConnectionState::Healthy {
            self.keep(connection, None);
        }
    }

    pub fn reconnected(&self, connection: &ConnectionId) {
        self.keep(connection, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_count_up_revocation_is_reported_once_and_success_clears_both() {
        let health = Health::new();
        let id = ConnectionId::from("c");
        assert_eq!(health.state(&id), ConnectionState::Healthy);
        assert_eq!(health.failing(&id, "x"), 1);
        assert_eq!(health.failing(&id, "y"), 2);
        assert!(health.revoked(&id, "gone"));
        assert!(!health.revoked(&id, "gone"));
        assert!(health.needs_reconnect(&id));
        assert_eq!(health.all().len(), 1);
        health.reconnected(&id);
        assert_eq!(health.state(&id), ConnectionState::Healthy);
        assert_eq!(health.failing(&id, "z"), 1);
    }

    #[derive(Debug, Default)]
    struct Kept(Mutex<BTreeMap<ConnectionId, ConnectionState>>);

    impl Shelf for Kept {
        fn all(&self) -> Option<BTreeMap<ConnectionId, ConnectionState>> {
            Some(self.0.lock().unwrap_or_else(PoisonError::into_inner).clone())
        }

        fn keep(&self, connection: &ConnectionId, state: Option<&ConnectionState>) {
            let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match state {
                Some(state) => kept.insert(connection.clone(), state.clone()),
                None => kept.remove(connection),
            };
        }
    }

    #[test]
    fn what_one_server_finds_out_about_a_connection_the_others_know_and_a_reconnection_clears_it_everywhere() {
        let shelf = Arc::new(Kept::default());
        let (one, two) = (Health::new(), Health::new());
        one.share(shelf.clone());
        two.share(shelf);
        let id = ConnectionId::from("c");
        assert!(one.revoked(&id, "gone"));
        assert!(two.needs_reconnect(&id));
        assert!(!two.revoked(&id, "gone"), "it was already told by the other server");
        two.reconnected(&id);
        std::thread::sleep(READ_EVERY + Duration::from_millis(100));
        assert_eq!(one.state(&id), ConnectionState::Healthy);
    }

    #[test]
    fn states_serialize_for_the_interface() {
        let state = ConnectionState::NeedsReconnect { reason: "r".into() };
        assert_eq!(
            serde_json::to_value(state).ok(),
            Some(serde_json::json!({"state": "needs_reconnect", "reason": "r"}))
        );
    }
}
