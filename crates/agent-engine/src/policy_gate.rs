use std::sync::{Mutex, PoisonError};

use domain::audit::{self, FailureStage};
use domain::memory::MemoryPolicy;
use domain::permission::hard::Floor;
use domain::permission::{
    AskOutcome, Call, Decision, Effect, Layer, MemoryAccess, PolicyEngine, Reason, Surface, Verdict,
};
use serde_json::Value;

use crate::conduct::{Told, told};

const MEMORY_FILE: &str = "safety/memory.ts";
const MEMORY_EXPORT: &str = "memory";

#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub surface: Surface,
    pub stage: &'a str,
    pub owner: &'a str,
    pub operation: Option<&'a str>,
}

impl<'a> Asked<'a> {
    pub fn told(&self, outcome: AskOutcome, tool: &'a str) -> Told<'a> {
        let told = Told::new(outcome, self.surface, tool);
        match self.operation {
            Some(operation) => told.operation(operation),
            None => told,
        }
    }
}

type Graph = Result<(String, Vec<(String, String)>), String>;

static MEMORY_POLICY: Mutex<Option<(Graph, MemoryPolicy)>> = Mutex::new(None);

pub fn starting() -> domain::permission::Starting {
    let layers = content::layers(domain::permission::starting::FILE);
    let (starting, problems) = domain::permission::Starting::read(&layers);
    for problem in problems {
        tracing::warn!(%problem, "a layer of the starting allowed list is left out");
    }
    starting
}

pub use crate::tools::hard_floor::{Sealed, seal};

pub fn floor() -> Floor {
    crate::tools::hard_floor::floor(None)
}

pub fn decide(asked: Asked<'_>, call: &Call<'_>) -> Verdict {
    decide_under(&crate::tools::hard_floor::floor(None), asked, call)
}

pub fn decide_under(floor: &Floor, asked: Asked<'_>, call: &Call<'_>) -> Verdict {
    let allowed = domain::permission::allowed::global();
    let listed = PolicyEngine::unattended(call, allowed.as_ref());
    settled(asked, call.tool, floored(floor, asked, call, listed))
}

fn floored(floor: &Floor, asked: Asked<'_>, call: &Call<'_>, listed: Decision) -> Decision {
    let tightened = floor.tightened(call, listed.verdict.clone());
    if tightened == listed.verdict {
        return listed;
    }
    let blocked = |reason: &Reason| told(&asked.told(AskOutcome::BlockedByPolicy, call.tool).reason(reason));
    match tightened.without_the_user(blocked) {
        Verdict::Deny(reason) => Decision::deny(reason, Layer::Floor),
        verdict => Decision { verdict, layer: Some(Layer::Floor) },
    }
}

pub fn memory(asked: Asked<'_>, tool: &str, access: MemoryAccess, application: Option<&str>) -> Verdict {
    memory_under(&memory_policy(), asked, tool, access, application)
}

pub fn memory_under(
    policy: &MemoryPolicy,
    asked: Asked<'_>,
    tool: &str,
    access: MemoryAccess,
    application: Option<&str>,
) -> Verdict {
    let effects = [Effect::Memory(access)];
    let listed = decide(asked, &Call { tool, subject: access.word(), effects: &effects });
    if listed != Verdict::Allow {
        return listed;
    }
    match policy.refusal(asked.surface, access, application) {
        Some(why) => settled(asked, tool, Decision::deny(format!("{tool} is blocked because {why}"), Layer::Memory)),
        None => Verdict::Allow,
    }
}

pub fn memory_policy() -> MemoryPolicy {
    let folder = content::folder();
    let source = content::user_text(folder.as_deref(), MEMORY_FILE).or_else(|| content::builtin_text(MEMORY_FILE));
    let Some(source) = source else { return MemoryPolicy::default() };
    let graph = content::modules_with(folder.as_deref(), MEMORY_FILE, &source);
    let mut kept = MEMORY_POLICY.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, policy)) = kept.as_ref().filter(|(known, _)| *known == graph) {
        return policy.clone();
    }
    let policy = policy_in(&graph);
    *kept = Some((graph, policy.clone()));
    policy
}

pub fn policy_of(source: &str) -> MemoryPolicy {
    policy_in(&content::modules_with(content::folder().as_deref(), MEMORY_FILE, source))
}

fn policy_in(graph: &Graph) -> MemoryPolicy {
    let read = graph.clone().and_then(|(entry, modules)| script::exported_in(&modules, &entry, MEMORY_EXPORT));
    match read {
        Ok(Value::Null) => MemoryPolicy::default(),
        Ok(value) => MemoryPolicy::of(Some(value)),
        Err(error) => {
            tracing::warn!(%error, file = MEMORY_FILE, "the memory policy did not load, so memory stays closed");
            MemoryPolicy::refusing()
        }
    }
}

fn settled(asked: Asked<'_>, tool: &str, decision: Decision) -> Verdict {
    if let (Verdict::Deny(reason), Some(layer)) = (&decision.verdict, decision.layer) {
        blocked(asked, tool, reason, layer);
    }
    decision.verdict
}

pub fn blocked(asked: Asked<'_>, tool: &str, reason: &str, layer: Layer) {
    blocked_as(asked, tool, reason, layer, &audit::code::denied(layer.word()));
}

pub fn blocked_as(asked: Asked<'_>, tool: &str, reason: &str, layer: Layer, code: &str) {
    tracing::warn!(
        target: "audit",
        surface = asked.surface.word(),
        stage = asked.stage,
        user = asked.owner,
        tool,
        reason,
        layer = layer.word(),
        decision.code = code,
        policy.version = %version(),
        failure.stage = FailureStage::Authorization.word(),
        outcome = "denied",
        "policy.blocked"
    );
}

pub fn version() -> String {
    let allowed = domain::permission::allowed::global();
    let listed = allowed.and_then(|allowed| serde_json::to_string(&allowed).ok()).unwrap_or_default();
    let floor = crate::tools::hard_floor::sources();
    let files = floor.iter().map(|(name, text)| (name.as_str(), text.as_str()));
    domain::factory::generation(files.chain([("permissions", listed.as_str())]))
}

pub fn unasked(asked: Asked<'_>, tool: &str) -> String {
    let reason = told(&asked.told(AskOutcome::Unavailable, tool));
    blocked_as(asked, tool, &reason, Layer::List, audit::code::UNATTENDED);
    AskOutcome::Unavailable.refusal(&reason)
}

pub fn unattended(asked: Asked<'_>, tool: &str, reason: &Reason, code: &str) -> String {
    let reason = told(&asked.told(AskOutcome::Unavailable, tool).reason(reason));
    blocked_as(asked, tool, &reason, Layer::Declared, code);
    AskOutcome::Unavailable.refusal(&reason)
}

pub fn subject(action: &str, args: &Value) -> String {
    let shown = crate::mcp::summary_of(args);
    if shown.is_empty() { action.to_owned() } else { format!("{action} {shown}") }
}

pub fn refusal(reason: &str) -> String {
    AskOutcome::BlockedByPolicy.refusal(reason)
}

#[cfg(test)]
mod tests {
    use domain::memory::MemoryScope;
    use serde_json::json;

    use super::*;

    const ASKED: Asked<'static> = Asked { surface: Surface::Mcp, stage: "tools/call", owner: "local", operation: None };

    #[test]
    fn the_shipped_memory_policy_keeps_every_surface_reading_and_writing() {
        let policy = policy_of(&content::builtin_text(MEMORY_FILE).expect("shipped"));
        for surface in Surface::ALL {
            for access in [MemoryAccess::Read, MemoryAccess::Write(MemoryScope::Global)] {
                assert_eq!(policy.refusal(surface, access, None), None, "{surface:?} {access:?}");
            }
        }
    }

    #[test]
    fn a_memory_policy_that_refuses_the_scope_blocks_with_its_reason() {
        let policy = MemoryPolicy::of(Some(json!({ "write": { "mcp": ["repository"] } })));
        let access = MemoryAccess::Write(MemoryScope::Global);
        let Verdict::Deny(reason) = memory_under(&policy, ASKED, "memory_remember", access, None) else {
            panic!("the global scope is not the mcp's to write");
        };
        assert!(reason.contains("global scope"), "{reason}");
        let fine = MemoryAccess::Write(MemoryScope::Repository);
        assert_eq!(memory_under(&policy, ASKED, "memory_remember", fine, None), Verdict::Allow);
    }

    #[test]
    fn the_operation_asked_reaches_every_outcome() {
        let merging = Asked { operation: Some("code.merge"), ..ASKED };
        for outcome in AskOutcome::ALL {
            assert_eq!(merging.told(outcome, "x").operation, Some("code.merge"), "{outcome:?}");
            assert_eq!(ASKED.told(outcome, "x").operation, None, "{outcome:?}");
        }
    }

    #[test]
    fn a_refusal_names_the_policy_and_a_missing_person() {
        let told = unasked(ASKED, "x_desk_create");
        assert!(told.starts_with("unavailable: x_desk_create asks a person first"), "{told}");
    }

    #[test]
    fn a_missing_or_null_export_opens_memory_and_a_broken_script_closes_it() {
        let write = MemoryAccess::Write(MemoryScope::Repository);
        for open in ["export const other = 1;", "export const memory = null;"] {
            assert_eq!(policy_of(open).refusal(Surface::Mcp, write, None), None, "{open}");
        }
        let broken = policy_of("export const memory = {;");
        assert!(broken.refusal(Surface::Mcp, write, None).is_some());
        assert!(broken.refusal(Surface::Chat, MemoryAccess::Read, None).is_some());
        let thrown = policy_of("throw new Error('no');");
        assert!(thrown.refusal(Surface::Workflow, MemoryAccess::Read, None).is_some());
    }

    #[test]
    fn the_floor_refuses_what_it_would_ask_a_person_for_when_no_one_is_there() {
        let floor = Floor::default();
        let effects: [Effect; 0] = [];
        let hidden = Call { tool: "x_desk_comment", subject: "desk.comment ok\u{202E}exe", effects: &effects };
        let Verdict::Deny(reason) = decide_under(&floor, ASKED, &hidden) else {
            panic!("a hidden character is never sent unattended");
        };
        assert!(reason.contains("safety floor"), "{reason}");
        let plain = Call { tool: "x_code_merge", subject: "code.merge 7", effects: &effects };
        assert_eq!(decide_under(&floor, ASKED, &plain), Verdict::Allow);
    }
}
