use std::collections::{HashMap, HashSet};

use app::EngineEvent;
use domain::RunId;
use domain::effect::{Effect, EffectOutcome, IdempotencyKey};
use domain::workflow::{Ending, StepState, WorkItem};
use serde_json::Value;

use crate::trace::{Trace, short};

const HELD_EVENTS: usize = 2048;

#[derive(Debug)]
pub struct Asked {
    pub step: String,
    pub asked: Option<String>,
    pub view: Value,
}

#[derive(Default)]
pub struct Seen {
    requested: HashSet<String>,
    settled: HashSet<String>,
    steps: HashMap<String, StepState>,
    sessions: HashMap<String, String>,
    started: HashMap<RunId, String>,
    runs: HashMap<RunId, String>,
    held: HashMap<RunId, Vec<EngineEvent>>,
    pub asked: HashSet<String>,
    pub waiting: Vec<Asked>,
    pub last: Option<WorkItem>,
}

pub fn step_label(step: &str) -> &str {
    if step.is_empty() { "item" } else { step }
}

pub fn numbered(key: &IdempotencyKey) -> String {
    let step = step_label(&key.step);
    if key.attempt > 1 { format!("{step}#{} (try {})", key.seq, key.attempt) } else { format!("{step}#{}", key.seq) }
}

pub fn effect_named(effect: &Effect) -> String {
    match effect {
        Effect::AgentRun { agent, .. } => format!("agent {agent}"),
        Effect::Exec { command, .. } => format!("exec {}", short(command)),
        Effect::ConnectorCall(call) => format!("call {}.{}", call.capability, call.action),
        Effect::WaitPoll { call, .. } => format!("poll {}.{}", call.capability, call.action),
        Effect::WaitHuman { .. } => "waits for a person".to_owned(),
        other => serde_json::to_value(other)
            .ok()
            .and_then(|value| value["type"].as_str().map(str::to_owned))
            .unwrap_or_default(),
    }
}

pub fn outcome_said(outcome: &EffectOutcome) -> String {
    match outcome {
        EffectOutcome::Ok { value } => format!("ok {}", short(&value.to_string())),
        EffectOutcome::Failed { message, .. } => format!("failed {}", short(message)),
        EffectOutcome::TimedOut => "timed out".to_owned(),
        EffectOutcome::Cancelled => "cancelled".to_owned(),
    }
}

pub fn ended_with(ending: Option<Ending>) -> (bool, String) {
    match ending {
        Some(Ending::Finished { output, .. }) => (true, serde_json::to_string_pretty(&output).unwrap_or_default()),
        Some(Ending::Cancelled { reason }) => (false, format!("cancelled: {reason}")),
        None => (false, "the item ended without an outcome".to_owned()),
    }
}

impl Seen {
    pub fn session<W: std::io::Write>(&mut self, out: &mut Trace<W>, step: String, session: String) {
        let owned: Vec<RunId> =
            self.started.iter().filter(|(_, started)| **started == session).map(|(run, _)| *run).collect();
        self.sessions.insert(session, step.clone());
        for run in owned {
            self.runs.insert(run, step.clone());
            self.release(out, run);
        }
    }

    fn release<W: std::io::Write>(&mut self, out: &mut Trace<W>, run: RunId) {
        let label = self.runs.get(&run).map(|step| format!("[{step}] ")).unwrap_or_default();
        for event in self.held.remove(&run).unwrap_or_default() {
            out.event(&label, &event);
        }
    }

    pub fn engine<W: std::io::Write>(&mut self, out: &mut Trace<W>, run: RunId, event: &EngineEvent) {
        if let EngineEvent::SessionStarted(session) = event {
            self.started.insert(run, session.0.clone());
            if let Some(step) = self.sessions.get(&session.0).cloned() {
                self.runs.insert(run, step);
            }
        }
        if self.runs.contains_key(&run) {
            self.release(out, run);
            let label = self.runs.get(&run).map(|step| format!("[{step}] ")).unwrap_or_default();
            out.event(&label, event);
            return;
        }
        if event.is_terminal() {
            self.held.remove(&run);
            return;
        }
        let held = self.held.entry(run).or_default();
        if held.len() < HELD_EVENTS {
            held.push(event.clone());
        }
    }

    pub fn changes(&mut self, item: &WorkItem) -> Vec<String> {
        let mut lines = Vec::new();
        for step in &item.steps {
            if self.steps.get(&step.id) != Some(&step.state) {
                self.steps.insert(step.id.clone(), step.state);
                if step.state == StepState::WaitingHuman {
                    let asked = server::question(item, &step.id);
                    self.waiting.push(Asked { step: step.id.clone(), asked, view: step.view.clone() });
                }
                lines.push(format!("[{}] {:?}", step_label(&step.id), step.state).to_lowercase());
            }
        }
        for (key, entry) in &item.effects {
            let shown = numbered(&entry.request.key);
            if self.requested.insert(key.clone()) {
                lines.push(format!("→ {shown} {}", effect_named(&entry.request.effect)));
            }
            if let Some(outcome) = &entry.outcome
                && self.settled.insert(key.clone())
            {
                lines.push(format!("← {shown} {}", outcome_said(outcome)));
            }
        }
        self.last = Some(item.clone());
        lines
    }
}

#[cfg(test)]
mod tests {
    use domain::SessionId;
    use domain::effect::EffectRequest;
    use domain::workflow::{EffectEntry, StepRun};
    use serde_json::json;

    use super::*;
    use crate::trace::Style;

    #[test]
    fn each_step_and_effect_is_told_once_when_it_starts_and_once_when_it_settles() {
        let mut item = WorkItem::default();
        item.steps.push(StepRun { id: "plan".into(), state: StepState::Running, ..Default::default() });
        let key = IdempotencyKey::new("i", "plan", None, 1, 1);
        let request = EffectRequest::new(key, Effect::AgentRun { agent: "planner".into(), input: json!({}) });
        item.effects.insert("1".into(), EffectEntry { request, outcome: None, progress: Value::Null });
        let mut seen = Seen::default();
        assert_eq!(seen.changes(&item), ["[plan] running", "→ plan#1 agent planner"]);
        assert!(seen.changes(&item).is_empty());
        if let Some(entry) = item.effects.get_mut("1") {
            entry.outcome = Some(EffectOutcome::Ok { value: json!({ "text": "feito" }) });
        }
        item.steps[0].state = StepState::Passed;
        assert_eq!(seen.changes(&item), ["[plan] passed", r#"← plan#1 ok {"text":"feito"}"#]);
    }

    #[test]
    fn a_run_is_shown_once_it_is_known_to_be_the_item_s_and_others_are_dropped() {
        let (ours, other) = (RunId::new(), RunId::new());
        let mut out = Vec::new();
        let mut seen = Seen::default();
        {
            let mut trace = Trace::new(&mut out, Style::Chat, false);
            seen.engine(&mut trace, ours, &EngineEvent::SessionStarted(SessionId("s1".into())));
            seen.engine(&mut trace, ours, &EngineEvent::TextDelta("nosso".into()));
            seen.engine(&mut trace, other, &EngineEvent::TextDelta("alheio".into()));
            seen.engine(&mut trace, other, &EngineEvent::Cancelled);
            seen.session(&mut trace, "plan".into(), "s1".into());
            seen.engine(&mut trace, ours, &EngineEvent::TextDelta(" texto".into()));
            trace.close();
        }
        let shown = String::from_utf8(out).expect("utf8");
        assert_eq!(shown, "session s1\nnosso texto\n");
    }

    #[test]
    fn a_finished_item_prints_its_output_and_a_cancelled_one_its_reason() {
        let finished = Ending::Finished { output: json!({ "ok": true }), delivered: None };
        assert_eq!(ended_with(Some(finished)), (true, "{\n  \"ok\": true\n}".to_owned()));
        assert_eq!(
            ended_with(Some(Ending::Cancelled { reason: "parou".into() })),
            (false, "cancelled: parou".to_owned())
        );
        assert!(!ended_with(None).0);
    }
}
