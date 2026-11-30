use async_trait::async_trait;
use connectors::ExternalEvent;
use domain::workflow::{ItemId, WorkflowEvent};

use crate::error::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Announced {
    Heard,
    Unheard,
    Overtaken,
}

#[async_trait]
pub trait EventSink: Send + Sync + std::fmt::Debug {
    async fn deliver(&self, event: &ExternalEvent) -> Result<usize, Error>;

    async fn trigger(&self, event: &ExternalEvent) -> Result<usize, Error>;

    async fn announce_at(
        &self,
        event: &ExternalEvent,
        item: &ItemId,
        version: u64,
        told: &[WorkflowEvent],
    ) -> Result<Announced, Error>;

    async fn record_at(&self, item: &ItemId, version: u64, events: &[WorkflowEvent]) -> Result<bool, Error>;

    async fn record(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<(), Error>;
}
