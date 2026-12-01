use domain::effect::{Effect, IdempotencyKey};
use domain::workflow::{EffectEntry, ItemId, WorkflowEvent};
use serde_json::{Value, json};

use crate::agent::Failure;
use crate::error::Result;
use crate::protocol::{Command, EXEC, SCRIPT};
use crate::shared::Shared;

const STARTED: &str = "started";
const INTERRUPTED: &str = "interrupted";
pub const AGAIN: &str = "again";

pub fn asked_again(progress: &Value) -> u64 {
    progress[AGAIN].as_u64().unwrap_or(0)
}

fn proven(command: &Command) -> bool {
    let pure = command.kind == SCRIPT && command.args["pure"].as_bool() == Some(true);
    let retried = command.retry.as_ref().is_some_and(|retry| retry["max"].as_u64().is_some_and(|max| max > 1));
    pure || retried || !matches!(command.kind.as_str(), EXEC | SCRIPT)
}

pub fn begin(shared: &Shared, item: &ItemId, command: &Command, key: &IdempotencyKey) -> std::result::Result<(), Failure> {
    let Some(claim) = store::fence::current().filter(|_| !proven(command)) else { return Ok(()) };
    let mut interrupted = false;
    let marked = shared.append_if(item, |state| {
        let progress = &state.effects.get(&key.to_string())?.progress;
        let again = asked_again(progress);
        let known = progress[STARTED]["epoch"].as_i64();
        if known == Some(claim.epoch) {
            return None;
        }
        let told = &progress[INTERRUPTED];
        let same = told["epoch"].as_i64() == known;
        let allowed = same && told[AGAIN].as_u64().is_some_and(|before| again > before);
        interrupted = known.is_some() && !allowed;
        let data = match (interrupted, same) {
            (true, true) => return None,
            (true, false) => json!({ INTERRUPTED: { "epoch": known, AGAIN: again } }),
            (false, _) => json!({ STARTED: { "epoch": claim.epoch, "holder": claim.holder } }),
        };
        Some(vec![WorkflowEvent::EffectProgress { key: key.clone(), data }])
    });
    if let Err(error) = marked {
        return Err(Failure::Class(domain::effect::ErrorClass::Transient, error.to_string()));
    }
    if interrupted {
        let language = crate::texts::of_item(shared, item);
        return Err(Failure::Blocked(crate::texts::interrupted(language, &shown(command))));
    }
    Ok(())
}

fn shown(command: &Command) -> String {
    let field = if command.kind == EXEC { "command" } else { "name" };
    command.text(field).chars().take(120).collect()
}

fn works(entry: &EffectEntry) -> bool {
    entry.outcome.is_none()
        && !matches!(
            entry.request.effect,
            Effect::WaitHuman { .. } | Effect::WaitEvent { .. } | Effect::Sleep { .. } | Effect::Child { .. }
        )
}

pub fn again(shared: &Shared, item: &ItemId) -> Result<()> {
    if shared.config.servers.is_none() {
        return Ok(());
    }
    shared.append_if(item, |state| {
        let events: Vec<WorkflowEvent> = state
            .effects
            .values()
            .filter(|entry| works(entry))
            .map(|entry| WorkflowEvent::EffectProgress {
                key: entry.request.key.clone(),
                data: json!({ AGAIN: asked_again(&entry.progress) + 1 }),
            })
            .collect();
        (!events.is_empty()).then_some(events)
    })?;
    Ok(())
}
