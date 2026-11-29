use connectors::Connectors;
use domain::effect::{Effect, EffectRequest, IdempotencyKey};
use domain::workflow::{Impediment, WorkItem};
use serde_json::{Value, json};
use store::Store;

use crate::book::Book;
use crate::desired::{Desired, desired_of};
use crate::error::Error;
use crate::policy::{Local, ReconcilePolicy};

#[derive(Clone, Debug, PartialEq)]
pub enum Pushed {
    NotSynced,
    NoReference,
    NoConnection(String),
    Done(Vec<Value>),
}

pub async fn push(
    connectors: &Connectors,
    store: &Store,
    item: &WorkItem,
    request: &EffectRequest,
    policy: ReconcilePolicy,
) -> Result<Pushed, Error> {
    let mut desired = desired_of(item, policy);
    let (local, value) = match &request.effect {
        Effect::StatusSet { name } => (Local::Status, json!(name)),
        Effect::ImpedimentSet { on, reason } => {
            desired.impediment = on.then(|| Impediment { reason: reason.clone() });
            (Local::Impediment, json!(on))
        }
        _ => return Ok(Pushed::NotSynced),
    };
    send(connectors, store, &desired, (&local, &value), &request.key).await
}

async fn send(
    connectors: &Connectors,
    store: &Store,
    desired: &Desired,
    pushed: (&Local, &Value),
    key: &IdempotencyKey,
) -> Result<Pushed, Error> {
    let (local, value) = pushed;
    let declared: Vec<_> = desired.policy.keeping(local).filter(|(_, field)| field.reapply.is_some()).collect();
    if declared.is_empty() {
        return Ok(Pushed::NotSynced);
    }
    let book = Book::load(store)?;
    let charged =
        domain::origin::Attribution::of_step(key.item.clone(), key.step.clone(), domain::origin::Origin::Step);
    let mut done = Vec::new();
    for (name, field) in declared {
        let Some(again) = &field.reapply else { continue };
        for reference in desired.of_kind(&field.on).filter(|reference| !reference.done) {
            let connection = reference.connection.as_deref();
            let Some(entry) = book.resolve_for(&desired.owner, connection, again.capability()) else {
                return Ok(Pushed::NoConnection(again.capability().to_owned()));
            };
            let args = again.args_with(&crate::reconcile::vars(desired, reference, value, name));
            let keyed = if done.is_empty() { key.to_string() } else { format!("{key}/{}", reference.subject) };
            let connectors =
                connectors.call_for(Some(&charged), &entry.connection, &entry.settings, &again.action, &args, &keyed);
            done.push(connectors.await?);
        }
    }
    Ok(if done.is_empty() { Pushed::NoReference } else { Pushed::Done(done) })
}
