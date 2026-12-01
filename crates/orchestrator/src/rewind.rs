use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use domain::workflow::{ItemId, WorkflowEvent};
use serde_json::Value;

use crate::agent::rewind_session;
use crate::error::{Error, Result};
use crate::events::Wake;
use crate::git;
use crate::ledger::Ledger;
use crate::places::{Stay, names};
use crate::protocol::{AGENT, kind_of};
use crate::runner::ensure;
use crate::shared::Shared;

const SOON: Duration = Duration::from_secs(5);
const SESSION_TRIES: u32 = 6;

pub async fn rewind(shared: &Arc<Shared>, id: &ItemId, step: &str) -> Result<()> {
    let ledger = Ledger::load(&shared.store, id)?;
    let cut = ledger.cut(step).ok_or_else(|| Error::UnknownStep(step.to_owned()))?;
    rewind_to(shared, id, &ledger, step, cut, true).await
}

pub async fn rewind_at(shared: &Arc<Shared>, id: &ItemId, ledger: &Ledger, step: &str, cut: u64) -> Result<()> {
    rewind_to(shared, id, ledger, step, cut, false).await
}

async fn rewind_to(
    shared: &Arc<Shared>,
    id: &ItemId,
    ledger: &Ledger,
    step: &str,
    cut: u64,
    may_reopen: bool,
) -> Result<()> {
    let first = ledger
        .requested
        .range(cut..)
        .filter(|(_, request)| kind_of(&request.effect) == AGENT)
        .find_map(|(seq, _)| ledger.value(*seq).cloned());
    let mut session = None;
    if let Some(agent) = first {
        let (stay, busy) = match crate::agent::worktrees(shared, id, None, Some(SOON)).await {
            Ok((_, stay)) => (stay, false),
            Err(error) => {
                tracing::warn!(?error, item = %id, "the item's worktrees could not be made again");
                (Stay::default(), shared.config.servers.is_some())
            }
        };
        if busy {
            ask_resets(shared, &agent)?;
            session = Some(agent);
        } else {
            restore(shared, &agent).await;
            stay.settle(shared).await;
        }
    }
    shared.changed(id, |state| {
        let stands = !shared.rewound_since(id, state, ledger.version)? && (!state.is_ended() || may_reopen);
        Ok(stands.then(|| vec![WorkflowEvent::Rewound { to: step.to_owned(), at: Some(cut) }]))
    })?;
    ensure(shared, id);
    shared.wake(id, Wake::Rerun);
    if let Some(agent) = session {
        let rewinding = Arc::clone(shared);
        shared.spawn(async move { session_later(&rewinding, &agent).await });
    }
    Ok(())
}

fn here(shared: &Shared, path: &str) -> PathBuf {
    match shared.config.servers {
        Some(_) => names::here(&shared.config.data, Path::new(path)),
        None => PathBuf::from(path),
    }
}

fn bases(shared: &Shared, agent: &Value) -> Vec<(PathBuf, String)> {
    let listed = agent["repositories"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut places: Vec<(PathBuf, String)> = listed
        .iter()
        .filter_map(|repo| Some((here(shared, repo["worktree"].as_str()?), repo["base"].as_str()?.to_owned())))
        .collect();
    if places.is_empty()
        && let (Some(worktree), Some(base)) = (agent["worktree"].as_str(), agent["base"].as_str())
    {
        places.push((here(shared, worktree), base.to_owned()));
    }
    places
}

fn ask_resets(shared: &Shared, agent: &Value) -> Result<()> {
    for (place, base) in bases(shared, agent) {
        if let Some(name) = names::tail(&place) {
            shared.store.ask_reset(&name, Some(&base))?;
        }
    }
    Ok(())
}

async fn session_later(shared: &Shared, agent: &Value) {
    for _ in 0..SESSION_TRIES {
        tokio::time::sleep(SOON).await;
        if rewound(shared, agent).await {
            return;
        }
    }
}

async fn restore(shared: &Shared, agent: &Value) {
    for (place, base) in bases(shared, agent) {
        let _ = tokio::task::spawn_blocking(move || git::restore(&place, &base)).await;
    }
    rewound(shared, agent).await;
}

async fn rewound(shared: &Shared, agent: &Value) -> bool {
    let Some(worktree) = agent["worktree"].as_str().map(|path| here(shared, path)) else { return true };
    let session = agent["session"].as_str();
    if let (Some(session), Some(checkpoint)) = (session, agent["checkpoint"].as_u64()) {
        let checkpoint = u32::try_from(checkpoint).unwrap_or(u32::MAX);
        return rewind_session(shared, worktree, session, checkpoint).await;
    }
    true
}
