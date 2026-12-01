use std::collections::HashMap;
use std::time::{Duration, Instant};

use domain::workflow::ItemId;

use super::places::At;
use super::{SERVER, Together, locked};
use crate::error::ApiResult;

const LASTS: Duration = Duration::from_secs(2);
const LOOKED_AGAIN: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
pub struct Steps {
    read: Option<Instant>,
    running: HashMap<String, ItemId>,
}

impl Steps {
    fn known(&self, session: &str) -> Option<Option<ItemId>> {
        let age = self.read?.elapsed();
        match self.running.get(session) {
            Some(item) if age < LASTS => Some(Some(item.clone())),
            None if age < LOOKED_AGAIN => Some(None),
            _ => None,
        }
    }
}

impl Together {
    fn running(&self) -> ApiResult<HashMap<String, ItemId>> {
        let mut running = HashMap::new();
        for item in self.store.active_items()? {
            for entry in item.effects.values().filter(|entry| entry.outcome.is_none()) {
                if let Some(session) = entry.progress["session"].as_str() {
                    running.insert(session.to_owned(), item.id.clone());
                }
            }
        }
        Ok(running)
    }

    fn item_running(&self, session: &str) -> ApiResult<Option<ItemId>> {
        if let Some(known) = locked(&self.steps).known(session) {
            return Ok(known);
        }
        let running = self.running()?;
        let found = running.get(session).cloned();
        *locked(&self.steps) = Steps { read: Some(Instant::now()), running };
        Ok(found)
    }

    fn server_of(&self, node: &str) -> ApiResult<String> {
        if let Some(known) = locked(&self.nodes).get(node) {
            return Ok(known.clone());
        }
        for row in self.store.server_rows(SERVER)? {
            let body: serde_json::Value = serde_json::from_str(&row.body).unwrap_or_default();
            if let Some(named) = body["node"].as_str() {
                locked(&self.nodes).insert(named.to_owned(), row.id.clone());
            }
        }
        Ok(locked(&self.nodes).get(node).cloned().unwrap_or_else(|| node.to_owned()))
    }

    pub fn item(&self, item: &ItemId) -> ApiResult<At> {
        match self.store.holder_of(&orchestrator::claim_of(item))? {
            None => Ok(At::Nobody),
            Some(node) if node == self.store.node() => Ok(At::Here),
            Some(node) => Ok(At::There(self.server_of(&node)?)),
        }
    }

    pub fn step(&self, session: &str) -> ApiResult<At> {
        match self.item_running(session)? {
            Some(item) => self.item(&item),
            None => Ok(At::Nobody),
        }
    }
}
