use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use domain::Language;
use domain::connection::{Capability, Connection, ConnectionId, ProviderKey};
use domain::effect::{Call, Effect, EffectOutcome, EffectRequest, ErrorClass, IdempotencyKey, next_retry};
use domain::origin::{Attribution, Origin};
use domain::workflow::{ItemId, WorkItem, WorkflowEvent};
use serde_json::{Value, json};
use sync::Pushed;
use tokio::io::AsyncWriteExt;
use tokio::task::AbortHandle;

use crate::agent::{AgentEffect, At, Failure, blocking, worktree};
use crate::error::Error;
use crate::events::Wake;
use crate::git;
use crate::ledger::Listened;
use crate::matching::event_matches;
use crate::places::Stay;
use crate::policy::Gated;
use crate::protocol::{
    AGENT, CALL, CHILD, Command, EVENT, EXEC, IMPEDIMENT, SCRIPT, SLEEP, STATUS, WAIT_HUMAN, WAIT_POLL,
};
use crate::shared::{EventWait, Shared, now_ms, timeout_timer};

const KEEP_TRIES: u32 = 200;
const KEEP_AGAIN: Duration = Duration::from_millis(100);
const KEEP_LONGEST: Duration = Duration::from_secs(5);

pub struct Launch {
    pub command: Command,
    pub key: IdempotencyKey,
    pub resume: Option<String>,
}

pub fn launch(
    shared: &Arc<Shared>,
    item: &ItemId,
    launch: Launch,
    unheard: &BTreeSet<u64>,
) -> crate::error::Result<Vec<AbortHandle>> {
    let mut tasks = Vec::new();
    if let Some(limit) = launch
        .command
        .timeout
        .map(Duration::from_millis)
        .or_else(|| shared.config.limits.timeouts.of(&launch.command.kind))
    {
        let id = timeout_timer(&launch.key);
        if let Some(at) = timer(shared, item, (&launch.key, &id), limit)? {
            tasks.push(fire_at(shared, item, (&launch.key, id), at, EffectOutcome::TimedOut));
        }
    }
    match launch.command.kind.as_str() {
        WAIT_HUMAN => {
            if let Some(value) = answered_before(shared, item, &launch.key, unheard)? {
                shared.resolve(item, &launch.key, EffectOutcome::Ok { value })?;
                return Ok(tasks);
            }
            if launch.command.args["sla"].is_object() {
                crate::deadlines::deliver(shared, item, &launch.key)?;
            }
            crate::chores::recap(shared, item, &launch.key.to_string());
        }
        CHILD => crate::children::start(shared, item, &launch.command, &launch.key)?,
        EVENT => listen(shared, item, &launch, unheard)?,
        SLEEP => {
            let ms = launch.command.args["ms"].as_u64().unwrap_or(0);
            let id = launch.key.to_string();
            if let Some(at) = timer(shared, item, (&launch.key, &id), Duration::from_millis(ms))? {
                tasks.push(fire_at(shared, item, (&launch.key, id), at, EffectOutcome::Ok { value: Value::Null }));
            }
        }
        _ => tasks.push(perform(shared, item, launch)),
    }
    Ok(tasks)
}

fn answered_before(
    shared: &Shared,
    item: &ItemId,
    key: &IdempotencyKey,
    unheard: &BTreeSet<u64>,
) -> crate::error::Result<Option<Value>> {
    let ledger = crate::ledger::Ledger::load(&shared.store, item)?;
    Ok(ledger.unheard_answer(key.seq, unheard).cloned())
}

fn listen(shared: &Shared, item: &ItemId, launch: &Launch, unheard: &BTreeSet<u64>) -> crate::error::Result<()> {
    let ledger = crate::ledger::Ledger::load(&shared.store, item)?;
    let kind = launch.command.text("kind");
    let asked = (kind.as_str(), &launch.command.args["filter"]);
    let state = shared.item(item)?;
    let found = crate::delivery::wait_of(shared, &state, &ledger, &launch.key, asked, unheard);
    let Some((wait, listened)) = found else { return Ok(()) };
    shared.waits.lock().unwrap_or_else(PoisonError::into_inner).push(wait.clone());
    match seen_before(shared, &wait, listened)? {
        Some(value) => {
            shared.forget_waits(item, Some(&launch.key));
            let message = (kind == crate::mail::RECEIVED).then(|| value["id"].as_str().map(str::to_owned)).flatten();
            shared.resolve(item, &launch.key, EffectOutcome::Ok { value })?;
            if let Some(id) = message {
                shared.store.settle_message(&id)?;
            }
        }
        None => shared.hurry(),
    }
    Ok(())
}

fn seen_before(shared: &Shared, wait: &EventWait, listened: Listened) -> crate::error::Result<Option<Value>> {
    let state = shared.item(&wait.item)?;
    let mut seen: Vec<(i64, Value)> = state
        .observed
        .values()
        .filter(|seen| seen.answers(&wait.kind) && seen.at >= listened.asked)
        .map(|seen| (seen.at, observed_value(shared, seen)))
        .filter(|(_, event)| !crate::anchored::outdated(&wait.anchors, event))
        .collect();
    seen.extend(crate::anchored::kept_since(shared, &wait.anchors)?);
    if let Some(logged) = crate::platform_events::logged(shared.config.platform, &wait.kind) {
        let told = crate::progress::told_since(shared, logged, listened.since)?;
        seen.extend(told.into_iter().map(|(at, event)| (at, serde_json::to_value(event).unwrap_or(Value::Null))));
    }
    if wait.kind == crate::mail::RECEIVED {
        seen.extend(crate::mail::unread(shared, &wait.item)?);
    }
    seen.retain(|(_, event)| !event["id"].as_str().is_some_and(|id| listened.taken.contains(id)));
    seen.extend(listened.lost.into_iter().filter(|lost| crate::anchored::still_new(&wait.anchors, lost)));
    seen.sort_by_key(|(at, _)| *at);
    Ok(seen.into_iter().map(|(_, value)| value).find(|value| event_matches(&wait.filter, value)))
}

fn observed_value(shared: &Shared, seen: &domain::workflow::Observed) -> Value {
    let at = jiff::Timestamp::from_millisecond(seen.at).map(|at| at.to_string()).unwrap_or_default();
    let connectors = &shared.config.connectors;
    let declared = || connectors.event(&seen.kind).map(|spec| spec.capability.to_string()).unwrap_or_default();
    let capability = if seen.capability.is_empty() { declared() } else { seen.capability.clone() };
    json!({
        "id": seen.id, "connection": seen.connection, "capability": capability,
        "kind": seen.kind, "aliases": seen.aliases, "subject": seen.subject, "data": seen.data, "at": at,
    })
}

pub(crate) fn timer(
    shared: &Shared,
    item: &ItemId,
    (key, id): (&IdempotencyKey, &str),
    after: Duration,
) -> crate::error::Result<Option<i64>> {
    let mut due = None;
    shared.append_if(item, |state| {
        if let Some(at) = state.timers.get(id) {
            due = Some(i64::try_from(*at).unwrap_or(i64::MAX));
            return None;
        }
        if !state.effects.get(&key.to_string()).is_some_and(|entry| entry.outcome.is_none()) {
            return None;
        }
        let at = now_ms().saturating_add(i64::try_from(after.as_millis()).unwrap_or(i64::MAX));
        due = Some(at);
        Some(vec![WorkflowEvent::TimerSet { id: id.to_owned(), at: u64::try_from(at).unwrap_or(0) }])
    })?;
    Ok(due)
}

fn fire_at(
    shared: &Arc<Shared>,
    item: &ItemId,
    (key, id): (&IdempotencyKey, String),
    at: i64,
    outcome: EffectOutcome,
) -> AbortHandle {
    let (shared_task, item, key) = (Arc::clone(shared), item.clone(), key.clone());
    shared.spawn(async move {
        let left = u64::try_from(at.saturating_sub(now_ms())).unwrap_or(0);
        tokio::time::sleep(Duration::from_millis(left)).await;
        let set = shared_task.item(&item).is_ok_and(|state| state.timers.contains_key(&id));
        if !set {
            return;
        }
        keep(&shared_task, &item, &key, outcome).await;
    })
}

fn perform(shared: &Arc<Shared>, item: &ItemId, launch: Launch) -> AbortHandle {
    let (task_shared, item) = (Arc::clone(shared), item.clone());
    shared.spawn(async move {
        let shared = task_shared;
        let outcome = match attempts(&shared, &item, &launch).await {
            Ok(value) => EffectOutcome::Ok { value },
            Err(Failure::Class(class, message)) => EffectOutcome::Failed { class, message },
            Err(Failure::Blocked(reason)) => {
                shared.wake(&item, Wake::Blocked(launch.key.seq));
                if let Err(error) = crate::runner::block(&shared, &item, &launch.key, &reason) {
                    tracing::warn!(%error, "a blocked effect could not be recorded");
                }
                return;
            }
        };
        keep(&shared, &item, &launch.key, outcome).await;
    })
}

async fn keep(shared: &Arc<Shared>, item: &ItemId, key: &IdempotencyKey, outcome: EffectOutcome) {
    for tried in 0..KEEP_TRIES {
        match shared.resolve(item, key, outcome.clone()) {
            Ok(_) => return,
            Err(error @ (Error::Store(_) | Error::Contended(_))) if !error.lost() => {
                tracing::warn!(%error, tried, "an effect's result could not be kept yet");
                tokio::time::sleep(KEEP_AGAIN.saturating_mul(tried + 1).min(KEEP_LONGEST)).await;
            }
            Err(error) => {
                tracing::warn!(%error, "an effect's result could not be kept");
                return;
            }
        }
    }
}

pub const NEEDS_CONNECTION: &str = "connect an account for ";
pub const NEEDS_RECONNECT: &str = "reconnect the account: ";

fn roll() -> f64 {
    let bytes = uuid::Uuid::new_v4().into_bytes();
    f64::from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])) / f64::from(u32::MAX)
}

fn call_circuit(item: &ItemId, launch: &Launch) -> String {
    let action = launch.command.call().action;
    format!("call:{}:{}:{}", item, launch.key.step, action)
}

async fn attempts(shared: &Arc<Shared>, item: &ItemId, launch: &Launch) -> Result<Value, Failure> {
    let circuit = call_circuit(item, launch);
    if !shared.breaker_allow(&circuit) {
        return Err(Failure::Class(ErrorClass::Permanent, "this call is paused until the circuit closes".to_owned()));
    }
    let policy = launch.command.retry(&shared.config.limits.retry);
    prepare(shared, item, &launch.command).map_err(|error| Failure::permanent(error.to_string()))?;
    let mut attempt = 1;
    loop {
        let class = match once(shared, item, launch).await {
            Ok(value) => {
                shared.breaker_clear(&circuit);
                return Ok(value);
            }
            Err(Failure::Class(ErrorClass::Auth, message)) => {
                shared.breaker_trip(&circuit, ErrorClass::Auth);
                return Err(Failure::Blocked(format!("{NEEDS_RECONNECT}{message}")));
            }
            Err(Failure::Class(class, message)) => (class, message),
            Err(blocked) => return Err(blocked),
        };
        let Some(delay) = next_retry(&policy, attempt, &class.0) else {
            shared.breaker_trip(&circuit, class.0);
            return Err(Failure::Class(class.0, class.1));
        };
        tokio::time::sleep(policy.jittered(delay, roll())).await;
        attempt += 1;
    }
}

fn prepare(shared: &Shared, item: &ItemId, command: &Command) -> crate::error::Result<()> {
    match command.kind.as_str() {
        STATUS => shared.append_open(item, &[WorkflowEvent::StatusSet(command.text("name"))], || {}).map(|_| ()),
        IMPEDIMENT => {
            let on = command.args["on"].as_bool().unwrap_or(false);
            let reason = command.args["reason"].as_str().map(str::to_owned);
            shared.append_open(item, &[WorkflowEvent::ImpedimentSet { on, reason }], || {}).map(|_| ())
        }
        _ => Ok(()),
    }
}

fn here(shared: &Shared, state: &WorkItem, command: &Command) -> Command {
    let mut command = command.clone();
    if shared.config.servers.is_some() && matches!(command.kind.as_str(), AGENT | EXEC | SCRIPT) {
        let roots = crate::places::roots(shared, state);
        crate::places::names::translated(&mut command.args, &roots, &shared.config.data);
    }
    command
}

async fn once(shared: &Arc<Shared>, item: &ItemId, launch: &Launch) -> Result<Value, Failure> {
    let state = shared.item(item).map_err(|error| Failure::permanent(error.to_string()))?;
    let command = here(shared, &state, &launch.command);
    let key = format!("{}:{}", brand::connectors::MARKER.get(), launch.key);
    let owner = crate::owners::of(&shared.store, &state);
    let charged = Attribution::of_step(launch.key.item.clone(), launch.key.step.clone(), Origin::Step);
    let language = crate::agent::language_of(shared, &state.input);
    let who = Who { owner: &owner, language, charged: &charged, space: &state.input };
    match command.kind.as_str() {
        AGENT => {
            let effect = AgentEffect {
                shared,
                item,
                command: &command,
                key: &launch.key,
                resume: launch.resume.clone(),
                charge: std::sync::OnceLock::new(),
            };
            effect.run().await
        }
        EXEC => exec(shared, &state, &command, &launch.key).await,
        SCRIPT => crate::scripts::run(shared, &state, &command, &launch.key).await,
        CALL if command.call().action == crate::mail::SEND => {
            crate::mail::called(shared, item, &command.call(), &launch.key)
        }
        CALL if command.call().capability == crate::links::CAPABILITY => {
            crate::links::call(shared, item, &command.call())
        }
        CALL => {
            let gated = Gated { shared, item: &state, key: &launch.key, owner: &owner };
            call(who, &gated, &command, &key).await
        }
        WAIT_POLL => {
            let gated = Gated { shared, item: &state, key: &launch.key, owner: &owner };
            gated.check(&command.call()).await?;
            crate::reading::poll(&gated, who, &command, &key).await
        }
        STATUS | IMPEDIMENT => push(shared, &state, &command, &launch.key).await,
        other => Err(Failure::permanent(format!("the kernel does not know the command {other}"))),
    }
}

fn status_circuit(item: &WorkItem) -> String {
    let subject = sync::references_of(item, sync::ReconcilePolicy::default())
        .into_iter()
        .find(|found| found.kind == "issue")
        .map(|found| found.subject)
        .unwrap_or_else(|| "-".to_owned());
    format!("sync:{}:status:{subject}", item.id)
}

async fn push(shared: &Shared, item: &WorkItem, command: &Command, key: &IdempotencyKey) -> Result<Value, Failure> {
    let mut request = EffectRequest::new(key.clone(), command.effect());
    if let Effect::ImpedimentSet { on: false, .. } = request.effect {
        request.effect = Effect::ImpedimentSet { on: false, reason: None };
    }
    let policy = crate::sink::policy_for(shared, item).unwrap_or_default();
    match sync::push(&shared.config.connectors, &shared.store, item, &request, policy).await {
        Ok(Pushed::Done(_) | Pushed::NoReference | Pushed::NotSynced) => Ok(Value::Null),
        Ok(Pushed::NoConnection(capability)) => Err(Failure::Blocked(format!("{NEEDS_CONNECTION}{capability}"))),
        Err(error) if matches!(request.effect, Effect::StatusSet { .. }) && error.class() == ErrorClass::Permanent => {
            let key = status_circuit(item);
            shared.breaker_trip(&key, ErrorClass::Permanent);
            tracing::warn!(%error, circuit = %key, "the connection refused the status; the item keeps it here");
            Ok(json!({ "unsynced": error.to_string() }))
        }
        Err(error) => Err(Failure::Class(error.class(), error.to_string())),
    }
}

pub fn connection_of(shared: &Shared, owner: &str, space: &Value, call: &Call) -> Result<(Connection, Value), Failure> {
    let records =
        shared.store.connections_of(owner).map_err(|error| Failure::Class(ErrorClass::Transient, error.to_string()))?;
    let bound = crate::space::route::bound(&shared.store, space, &call.capability);
    let found = crate::space::route::chosen(records, call.connection.as_deref(), bound.as_deref(), &call.capability);
    let Some(record) = found else {
        let wanted = call.connection.clone().unwrap_or_else(|| call.capability.clone());
        return Err(Failure::Blocked(format!("{NEEDS_CONNECTION}{wanted}")));
    };
    let connection = Connection {
        id: ConnectionId::from(record.id.as_str()),
        provider: ProviderKey::from(record.provider.as_str()),
        label: record.label,
        account: record.account.unwrap_or_default(),
        capabilities: record.capabilities.iter().map(|name| Capability::from(name.as_str())).collect(),
    };
    Ok((connection, record.settings))
}

#[derive(Debug, Clone, Copy)]
pub struct Who<'a> {
    pub owner: &'a str,
    pub language: Language,
    pub charged: &'a Attribution,
    pub space: &'a Value,
}

async fn call(who: Who<'_>, gated: &Gated<'_>, command: &Command, key: &str) -> Result<Value, Failure> {
    let shared = gated.shared;
    let mut call = command.call();
    let objects = shared.config.objects.clone();
    let (mut args, owner) = (std::mem::take(&mut call.args), who.owner.to_owned());
    call.args = blocking(move || crate::kept::expand(&objects, &owner, &mut args).map(|()| args)).await??;
    if command.optional && call.connection.is_none() {
        match connection_of(shared, who.owner, who.space, &call) {
            Err(Failure::Blocked(_)) => return Ok(Value::Null),
            Err(other) => return Err(other),
            Ok(_) => {}
        }
    }
    let authorized = gated.check(&call).await?;
    let done = crate::reading::labelled(shared, who, &call, key).await.and_then(|read| gated.read(read));
    crate::operation_trail::recorded(gated, &call, &authorized, &done);
    done
}

pub(crate) async fn worktree_of(
    shared: &Arc<Shared>,
    item: &WorkItem,
    command: &Command,
) -> Result<(PathBuf, Stay), Failure> {
    let wanted = command.args["repository"].as_str().unwrap_or_default();
    let checkouts = shared.checkouts(item);
    let chosen = checkouts.iter().find(|checkout| checkout.id == wanted).or(checkouts.first()).cloned();
    let checkout = chosen.ok_or_else(|| Failure::permanent("the item has no repository"))?;
    let (branch, base) = (git::head_of(item, &checkout.id), git::base_of(item, &checkout.id));
    let (tree, stay) = worktree(shared, checkout, At { item, branch: &branch, base, wait: None }).await?;
    Ok((tree.path, stay))
}

async fn exec(
    shared: &Arc<Shared>,
    item: &WorkItem,
    command: &Command,
    key: &IdempotencyKey,
) -> Result<Value, Failure> {
    let named = crate::chores::ensure_branch(shared, item, &key.to_string());
    let (worktree, stay) = worktree_of(shared, &named, command).await?;
    let done = ran(shared, item, (command, key), worktree).await;
    stay.settle(shared).await;
    done
}

async fn ran(
    shared: &Shared,
    item: &WorkItem,
    (command, key): (&Command, &IdempotencyKey),
    worktree: PathBuf,
) -> Result<Value, Failure> {
    let cwd = command.args["cwd"].as_str().map_or_else(|| worktree.clone(), |dir| worktree.join(dir));
    let mut shell = platform::shell(&command.text("command"));
    platform::confine::as_owner(&mut shell, Some(&crate::owners::of(&shared.store, item)))
        .map_err(|error| Failure::Class(ErrorClass::Transient, format!("the command could not start: {error}")))?;
    let mut process = tokio::process::Command::from(shell);
    process.current_dir(&cwd).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    process.envs(crate::application::environment(&shared.store, &item.input));
    if let Some(env) = command.args["env"].as_object() {
        process.envs(
            env.iter()
                .map(|(key, value)| (key.clone(), value.as_str().map_or_else(|| value.to_string(), str::to_owned))),
        );
    }
    let input = command.args["input"].as_str().map(str::to_owned);
    process.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    crate::started::begin(shared, &item.id, command, key)?;
    let mut child = process
        .spawn()
        .map_err(|error| Failure::Class(ErrorClass::Transient, format!("the command could not start: {error}")))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(text.as_bytes()).await;
    }
    let output =
        child.wait_with_output().await.map_err(|error| Failure::Class(ErrorClass::Transient, error.to_string()))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let mut answer = json!({ "code": output.status.code().unwrap_or(-1), "output": format!("{stdout}{stderr}"), "stdout": stdout, "stderr": stderr });
    if command.args["keep"].is_array() {
        let (objects, wanted) = (shared.config.objects.clone(), command.args["keep"].clone());
        let keeping = blocking(move || crate::kept::keep(&objects, &worktree, &wanted)).await?;
        crate::kept::owned(&shared.store, &crate::owners::of(&shared.store, item), &keeping.kept);
        answer["kept"] = json!(keeping.kept);
        if !keeping.failed.is_empty() {
            answer["keepFailed"] = json!(keeping.failed);
        }
    }
    Ok(answer)
}
