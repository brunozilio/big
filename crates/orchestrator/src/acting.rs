use std::sync::{Arc, Weak};

use agent_engine::tools::hosted;
use domain::effect::{Effect, IdempotencyKey};
use domain::workflow::{ItemId, WorkItem, WorkflowEvent};
use serde_json::{Value, json};

use crate::api::Orchestrator;
use crate::shared::Shared;

pub const TOOL: &str = "SteerWorkflow";
pub const DIRECT: &str = "direct";
const CONTINUE: &str = "workflow.continue";
const MOST: usize = 20;

struct Acting {
    shared: Weak<Shared>,
    item: ItemId,
    key: Option<IdempotencyKey>,
    by: String,
    fence: Option<Arc<store::fence::Claim>>,
}

fn text<'a>(input: &'a Value, name: &str) -> Option<&'a str> {
    input[name].as_str().map(str::trim).filter(|text| !text.is_empty())
}

fn needed<'a>(input: &'a Value, name: &str) -> Result<&'a str, String> {
    text(input, name).ok_or_else(|| format!("The argument `{name}` is missing."))
}

fn allowed(shape: &Value, action: &str, name: Option<&str>) -> bool {
    match &shape["actions"][action] {
        Value::Bool(on) => *on,
        Value::Array(names) => name.is_none_or(|name| names.iter().any(|known| known == name)),
        _ => true,
    }
}

fn top_level(shape: &Value) -> Vec<String> {
    let steps = shape["steps"].as_array().into_iter().flatten();
    steps.filter_map(|step| step["id"].as_str()).map(str::to_owned).collect()
}

fn named(id: &str) -> bool {
    !id.is_empty() && id.len() <= 60 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

fn paused_at(item: &WorkItem) -> Option<String> {
    let offers = |view: &Value| view.to_string().contains(&format!("\"{CONTINUE}\""));
    item.pending_effects().find_map(|request| match &request.effect {
        Effect::WaitHuman { view, .. } if offers(view) => Some(request.key.step.clone()),
        _ => None,
    })
}

impl Acting {
    fn shared(&self) -> Result<Arc<Shared>, String> {
        self.shared.upgrade().ok_or_else(|| "The workflow is not running here any more.".to_owned())
    }

    fn state(&self, shared: &Shared) -> Result<WorkItem, String> {
        shared.item(&self.item).map_err(|error| error.to_string())
    }

    fn act(&self, input: &Value) -> Result<String, String> {
        let shared = self.shared()?;
        let item = self.state(&shared)?;
        let shape = Orchestrator::of(Arc::clone(&shared)).shape_within(&item.workflow, &item.input).unwrap_or(Value::Null);
        let action = needed(input, "action")?;
        match action {
            "look" => Ok(self.looked(&shared, &item, &shape)),
            "pause" | "back" | "add" if self.key.is_none() => {
                Err(format!("Only the agent working on a step can {action}; here you can look or resume."))
            }
            "pause" if allowed(&shape, "pause", None) => {
                let pause = json!({ "pause": { "reason": text(input, "reason") } });
                self.direct(&shared, pause)?;
                Ok("The workflow stops when you finish this step and waits until the user, or you when asked, continues it.".into())
            }
            "back" => self.back(&shared, &item, &shape, input),
            "add" => self.add(&shared, &item, &shape, input),
            "resume" if allowed(&shape, "resume", None) => self.resume(&shared, &item),
            "pause" | "resume" => Err(format!("This workflow does not let agents {action} it.")),
            other => Err(format!("There is no action {other}: use look, pause, resume, back or add.")),
        }
    }

    fn looked(&self, shared: &Shared, item: &WorkItem, shape: &Value) -> String {
        let runs: Vec<Value> = item.steps.iter().map(|run| json!({ "id": run.id, "state": run.state })).collect();
        let types = shared.script_run(item).ok().map(|script| script.described["steps"].clone());
        json!({
            "workflow": item.workflow, "steps": top_level(shape), "runs": runs, "actions": shape["actions"],
            "stepTypes": types, "paused": paused_at(item).is_some(),
        })
        .to_string()
    }

    fn back(&self, shared: &Shared, item: &WorkItem, shape: &Value, input: &Value) -> Result<String, String> {
        let to = needed(input, "step")?;
        if shape["code"] == true {
            return Err("This workflow has no declared steps to go back to.".into());
        }
        let ran = item.steps.iter().any(|run| run.id == to);
        if !ran || to.contains('/') {
            return Err(format!("There is no earlier step {to}. Steps: {}.", top_level(shape).join(", ")));
        }
        if !allowed(shape, "back", Some(to)) {
            return Err(format!("This workflow does not let agents send it back to {to}."));
        }
        self.direct(shared, json!({ "back": { "to": to, "reason": text(input, "reason") } }))?;
        Ok(format!("When you finish, the workflow goes back to {to}; the work done so far is kept."))
    }

    fn add(&self, shared: &Shared, item: &WorkItem, shape: &Value, input: &Value) -> Result<String, String> {
        let (id, kind) = (needed(input, "id")?, needed(input, "step")?);
        if shape["code"] == true {
            return Err("Steps cannot be added to this workflow: it is written as code.".into());
        }
        if !named(id) {
            return Err("The id takes letters, digits, - and _, at most 60.".into());
        }
        if top_level(shape).iter().any(|known| known == id) || item.steps.iter().any(|run| run.id == id) {
            return Err(format!("There is already a step {id}."));
        }
        let script = shared.script_run(item).map_err(|error| error.to_string())?;
        let known = script.described["steps"].as_array().is_some_and(|all| all.iter().any(|name| name == kind));
        if !known {
            return Err(format!("There is no step type {kind}. Types: {}.", script.described["steps"]));
        }
        if !allowed(shape, "add", Some(kind)) {
            return Err(format!("This workflow does not let agents add {kind} steps."));
        }
        let options = if input["options"].is_object() { input["options"].clone() } else { json!({}) };
        let add = json!({ "id": id, "step": kind, "options": options, "reason": text(input, "reason") });
        self.direct(shared, json!({ "add": add }))?;
        Ok(format!("When you finish, the user is asked to approve the step {id}, which then runs right after this one."))
    }

    fn resume(&self, shared: &Arc<Shared>, item: &WorkItem) -> Result<String, String> {
        if self.key.is_some() {
            self.direct(shared, json!({ "pause": null }))?;
            return Ok("The workflow goes on when you finish this step.".into());
        }
        let step = paused_at(item).ok_or("The workflow is not paused by an agent.")?;
        let by = format!("agent:{}", self.by);
        let asked = Orchestrator::of(Arc::clone(shared)).human_input_by(&self.item, &step, CONTINUE, json!({}), &by);
        asked.map_err(|error| error.to_string())?;
        Ok("The workflow goes on.".into())
    }

    fn direct(&self, shared: &Shared, asked: Value) -> Result<(), String> {
        let key = self.key.as_ref().ok_or("There is no step to act from.")?;
        let mut full = false;
        let kept = || {
            shared.append_if(&self.item, |state| {
                let known = state.effects.get(&key.to_string())?.progress[DIRECT].as_array().cloned().unwrap_or_default();
                full = known.len() >= MOST;
                let all: Vec<Value> = known.into_iter().chain([asked.clone()]).collect();
                (!full).then(|| vec![WorkflowEvent::EffectProgress { key: key.clone(), data: json!({ DIRECT: all }) }])
            })
        };
        let kept = store::fence::inside(self.fence.clone(), kept).map_err(|error| error.to_string())?;
        if full {
            return Err(format!("This step already asked for {MOST} actions."));
        }
        if !kept {
            return Err("The task already ended.".into());
        }
        tracing::info!(target: "audit", user = %self.by, item = %self.item, action = %asked, "workflow.steered");
        Ok(())
    }
}

fn offered(client: u64, acting: Acting) {
    hosted::offer(client, TOOL, Arc::new(move |input, _workspace| acting.act(input).map(Value::String)));
}

pub fn offer(shared: &Arc<Shared>, client: u64, (item, key): (&ItemId, &IdempotencyKey), agent: &str) {
    let (shared, fence) = (Arc::downgrade(shared), store::fence::current());
    offered(client, Acting { shared, item: item.clone(), key: Some(key.clone()), by: agent.to_owned(), fence });
}

pub fn directions(item: &WorkItem, key: &IdempotencyKey) -> Value {
    let Some(entry) = item.effects.get(&key.to_string()) else { return Value::Null };
    let asked = entry.progress[DIRECT].as_array().cloned().unwrap_or_default();
    let dropped = asked.iter().rposition(|one| one.get("pause").is_some_and(Value::is_null));
    let kept: Vec<Value> = asked
        .into_iter()
        .enumerate()
        .filter(|(at, one)| one.get("pause").is_none() || dropped.is_none_or(|dropped| *at > dropped))
        .map(|(_, one)| one)
        .collect();
    if kept.is_empty() { Value::Null } else { Value::Array(kept) }
}

impl Orchestrator {
    pub fn offer_steering(&self, client: u64, session: &str, agent: &str) {
        let Some(post) = self.post() else { return };
        let item = ItemId::from(post.address_of(session).as_str());
        if !matches!(self.item(&item), Ok(Some(found)) if !found.is_ended()) {
            return;
        }
        let shared = Arc::downgrade(&self.shared);
        offered(client, Acting { shared, item, key: None, by: agent.to_owned(), fence: None });
    }
}
