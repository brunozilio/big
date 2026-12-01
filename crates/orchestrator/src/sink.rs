use std::sync::Weak;

use async_trait::async_trait;
use connectors::ExternalEvent;
use domain::workflow::{ItemId, WorkItem, WorkflowEvent};
use serde_json::Value;
use sync::{Announced, Error, EventSink, Policies, ReconcilePolicy};

use crate::api::Orchestrator;
use crate::shared::Shared;

#[derive(Debug)]
pub struct KernelSink {
    shared: Weak<Shared>,
}

impl KernelSink {
    pub fn new(shared: Weak<Shared>) -> KernelSink {
        KernelSink { shared }
    }

    fn orchestrator(&self) -> Result<Orchestrator, Error> {
        self.shared.upgrade().map(Orchestrator::of).ok_or_else(|| Error::Sink("the kernel has stopped".into()))
    }
}

fn failed(error: crate::error::Error) -> Error {
    Error::Sink(error.to_string())
}

#[async_trait]
impl EventSink for KernelSink {
    async fn deliver(&self, event: &ExternalEvent) -> Result<usize, Error> {
        self.orchestrator()?.deliver_event(event).map_err(failed)
    }

    async fn trigger(&self, event: &ExternalEvent) -> Result<usize, Error> {
        let orchestrator = self.orchestrator()?;
        let (event, fence) = (event.clone(), store::fence::current());
        tokio::task::spawn_blocking(move || store::fence::inside(fence, || orchestrator.trigger(&event)))
            .await
            .map_err(|error| Error::Sink(error.to_string()))?
            .map_err(failed)
    }

    async fn announce_at(
        &self,
        event: &ExternalEvent,
        item: &ItemId,
        version: u64,
        told: &[WorkflowEvent],
    ) -> Result<Announced, Error> {
        let orchestrator = self.orchestrator()?;
        let (event, item, told) = (event.clone(), item.clone(), told.to_vec());
        let fence = store::fence::current();
        let announced = move || orchestrator.announce_at(&event, &item, version, &told);
        tokio::task::spawn_blocking(move || store::fence::inside(fence, announced))
            .await
            .map_err(|error| Error::Sink(error.to_string()))?
            .map_err(failed)
    }

    async fn record_at(&self, item: &ItemId, version: u64, events: &[WorkflowEvent]) -> Result<bool, Error> {
        self.orchestrator()?.record_at(item, version, events).map_err(failed)
    }

    async fn record(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<(), Error> {
        self.orchestrator()?.record(item, events).map_err(failed)
    }
}

#[derive(Debug)]
pub struct DeclaredPolicies {
    shared: Weak<Shared>,
}

impl DeclaredPolicies {
    pub fn new(shared: Weak<Shared>) -> DeclaredPolicies {
        DeclaredPolicies { shared }
    }
}

fn named(described: &Value, name: &Value) -> Option<ReconcilePolicy> {
    let shapes = described["workflows"].as_array()?;
    shapes.iter().find(|shape| &shape["name"] == name).map(|shape| ReconcilePolicy::from_workflow(&shape["reconcile"]))
}

fn fallback(described: &Value) -> Option<ReconcilePolicy> {
    described.get("reconcile").map(ReconcilePolicy::from_workflow)
}

pub(crate) fn policy_for(shared: &Shared, item: &WorkItem) -> Option<ReconcilePolicy> {
    if let Ok(script) = shared.script_for(item) {
        return named(&script.described, &script.target["workflow"]).or_else(|| fallback(&script.described));
    }
    let wanted = Value::String(item.workflow.clone());
    let mut seen = None;
    let found = shared.resources_for(&item.input).workflows().into_iter().find_map(|workflow| {
        let script = shared.script_within(&item.input, &workflow).ok()?;
        let policy = named(&script.described, &wanted);
        seen = seen.take().or_else(|| fallback(&script.described));
        policy
    });
    found.or(seen)
}

impl Policies for DeclaredPolicies {
    fn policy_of(&self, item: &WorkItem) -> Option<ReconcilePolicy> {
        let shared = self.shared.upgrade()?;
        policy_for(&shared, item)
    }
}
