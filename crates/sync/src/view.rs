use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use domain::workflow::WorkItem;
use store::Store;

use crate::desired::{Desired, desired_of};
use crate::error::Error;
use crate::policy::ReconcilePolicy;

#[async_trait]
pub trait ItemView: Send + Sync + std::fmt::Debug {
    async fn active(&self) -> Result<Vec<Desired>, Error>;
}

pub trait Policies: Send + Sync + std::fmt::Debug {
    fn policy_of(&self, item: &WorkItem) -> Option<ReconcilePolicy>;
}

#[derive(Debug)]
pub struct StoreView {
    store: Arc<Store>,
    policies: RwLock<HashMap<String, ReconcilePolicy>>,
    declared: Option<Arc<dyn Policies>>,
}

impl StoreView {
    pub fn new(store: Arc<Store>) -> StoreView {
        StoreView { store, policies: RwLock::default(), declared: None }
    }

    pub fn declared_by(store: Arc<Store>, declared: Arc<dyn Policies>) -> StoreView {
        StoreView { store, policies: RwLock::default(), declared: Some(declared) }
    }

    pub fn set_policy(&self, workflow: &str, policy: ReconcilePolicy) {
        self.policies.write().unwrap_or_else(PoisonError::into_inner).insert(workflow.to_owned(), policy);
    }

    pub fn policy(&self, workflow: &str) -> ReconcilePolicy {
        self.policies.read().unwrap_or_else(PoisonError::into_inner).get(workflow).cloned().unwrap_or_default()
    }
}

#[async_trait]
impl ItemView for StoreView {
    async fn active(&self) -> Result<Vec<Desired>, Error> {
        let items = crate::stored::stored(&self.store, Store::active_items).await?;
        let Some(declared) = self.declared.clone() else {
            return Ok(items.iter().map(|item| desired_of(item, self.policy(&item.workflow))).collect());
        };
        let policies = tokio::task::spawn_blocking(move || {
            let found: Vec<Option<ReconcilePolicy>> = items.iter().map(|item| declared.policy_of(item)).collect();
            (items, found)
        })
        .await;
        let (items, found) = policies.map_err(|error| Error::Sink(format!("the reconcile policies stopped: {error}")))?;
        let policy = |(item, found): (&WorkItem, Option<ReconcilePolicy>)| {
            desired_of(item, found.unwrap_or_else(|| self.policy(&item.workflow)))
        };
        Ok(items.iter().zip(found).map(policy).collect())
    }
}

#[cfg(test)]
mod tests {
    use domain::workflow::{ItemId, WorkflowEvent};
    use serde_json::json;

    use super::*;
    use crate::policy::{DeclaredField, FieldPolicy};

    fn status(rule: FieldPolicy) -> ReconcilePolicy {
        ReconcilePolicy::default().with("state", DeclaredField { rule, on: "ticket".into(), local: "status".into(), ..DeclaredField::default() })
    }

    fn rule_of(desired: &Desired) -> Option<FieldPolicy> {
        desired.policy.field("state").map(|field| field.rule)
    }

    fn created(id: &str, workflow: &str) -> WorkflowEvent {
        WorkflowEvent::ItemCreated { id: ItemId::from(id), workflow: workflow.into(), parent: None, input: json!({}) }
    }

    #[tokio::test]
    async fn only_items_still_running_are_active_and_carry_their_workflow_policy() {
        let Ok(store) = Store::in_memory(0) else { panic!("store") };
        let store = Arc::new(store);
        assert!(store.append(&ItemId::from("a"), &[created("a", "w1")]).is_ok());
        let done = [created("b", "w2"), WorkflowEvent::Finished { output: json!(null), delivered: None }];
        assert!(store.append(&ItemId::from("b"), &done).is_ok());
        let view = StoreView::new(store);
        view.set_policy("w1", status(FieldPolicy::Local));
        let Ok(active) = view.active().await else { panic!("active") };
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].item, ItemId::from("a"));
        assert_eq!(rule_of(&active[0]), Some(FieldPolicy::Local));
        assert_eq!(view.policy("unknown"), ReconcilePolicy::default());
    }

    #[derive(Debug)]
    struct ByInput;

    impl Policies for ByInput {
        fn policy_of(&self, item: &WorkItem) -> Option<ReconcilePolicy> {
            (item.input["owner"] == "x").then(|| status(FieldPolicy::Remote))
        }
    }

    #[tokio::test]
    async fn a_declared_policy_is_read_per_item_and_the_named_one_stays_the_fallback() {
        let Ok(store) = Store::in_memory(0) else { panic!("store") };
        let store = Arc::new(store);
        let owned = WorkflowEvent::ItemCreated {
            id: ItemId::from("a"),
            workflow: "w".into(),
            parent: None,
            input: json!({ "owner": "x" }),
        };
        assert!(store.append(&ItemId::from("a"), &[owned]).is_ok());
        assert!(store.append(&ItemId::from("b"), &[created("b", "w")]).is_ok());
        let view = StoreView::declared_by(store, Arc::new(ByInput));
        view.set_policy("w", status(FieldPolicy::Local));
        let Ok(active) = view.active().await else { panic!("active") };
        let found: Vec<(String, Option<FieldPolicy>)> =
            active.iter().map(|desired| (desired.item.to_string(), rule_of(desired))).collect();
        assert_eq!(
            found,
            vec![("a".to_owned(), Some(FieldPolicy::Remote)), ("b".to_owned(), Some(FieldPolicy::Local))]
        );
    }
}
