use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use app::here::{Here, Verdict};
use app::{AgentAsk, AskId, AskKind, ClientCommand, Decision, EngineEvent, ServerEvent};
use domain::RunId;
use serde_json::Value;

const ASKED_HERE: &str = "here-";
const DENIED: &str = "the person did not allow it";

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: u64,
    pub tool: String,
    pub input: Value,
}

#[derive(Debug, Default)]
struct State {
    run: Option<RunId>,
    asks: HashMap<String, AskKind>,
    waiting: HashMap<String, Call>,
}

#[derive(Debug)]
pub struct Lent {
    here: Arc<Here>,
    state: Mutex<State>,
}

#[derive(Debug, PartialEq)]
pub enum Next {
    Told(Box<ServerEvent>),
    Runs(Call),
    Refused(u64, String),
    Nothing,
}

fn asked(event: &EngineEvent) -> Option<&AgentAsk> {
    match event {
        EngineEvent::Asked(ask) => Some(ask),
        EngineEvent::AgentEvent { event, .. } => asked(event),
        _ => None,
    }
}

impl Lent {
    pub fn of(here: Here) -> Lent {
        Lent { here: Arc::new(here), state: Mutex::default() }
    }

    pub fn here(&self) -> &Arc<Here> {
        &self.here
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn heard(&self, event: ServerEvent) -> Next {
        match event {
            ServerEvent::Call { call, tool, input } => self.called(Call { id: call, tool, input }),
            ServerEvent::CallStopped { call } => {
                self.here.stop(call);
                self.withdrawn(call)
            }
            ServerEvent::Run { run, event } => {
                if let Some(ask) = asked(&event).filter(|ask| !ask.id.0.starts_with(ASKED_HERE)) {
                    self.state().asks.insert(ask.id.0.clone(), ask.kind.clone());
                }
                Next::Told(Box::new(ServerEvent::Run { run, event }))
            }
            other => Next::Told(Box::new(other)),
        }
    }

    fn called(&self, call: Call) -> Next {
        match self.here.verdict(&call.tool, &call.input) {
            Verdict::Runs => Next::Runs(call),
            Verdict::Refused(reason) => Next::Refused(call.id, reason),
            Verdict::Asks => {
                let mut state = self.state();
                let Some(run) = state.run else { return Next::Refused(call.id, DENIED.to_owned()) };
                let id = format!("{ASKED_HERE}{}", call.id);
                let kind = AskKind::permission(call.tool.clone(), self.here.summary(&call.tool, &call.input), true);
                state.waiting.insert(id.clone(), call);
                Next::Told(Box::new(ServerEvent::Run { run, event: EngineEvent::Asked(AgentAsk { id: AskId(id), kind }) }))
            }
        }
    }

    fn withdrawn(&self, call: u64) -> Next {
        let mut state = self.state();
        let id = format!("{ASKED_HERE}{call}");
        match (state.waiting.remove(&id), state.run) {
            (Some(_), Some(run)) => {
                Next::Told(Box::new(ServerEvent::Run { run, event: EngineEvent::AskWithdrawn(AskId(id)) }))
            }
            _ => Next::Nothing,
        }
    }

    pub fn sending(&self, command: &ClientCommand) -> Option<Next> {
        match command {
            ClientCommand::SubmitPrompt { run, request } => {
                let mut state = self.state();
                state.run = Some(*run);
                state.asks.clear();
                state.waiting.clear();
                self.here.begins(request.policy.permission);
                None
            }
            ClientCommand::AnswerAsk { ask, decision, .. } => self.decided(&ask.0, decision),
            _ => None,
        }
    }

    fn decided(&self, ask: &str, decision: &Decision) -> Option<Next> {
        let mut state = self.state();
        if let Some(call) = state.waiting.remove(ask) {
            drop(state);
            let kind = AskKind::permission(call.tool.clone(), self.here.summary(&call.tool, &call.input), true);
            self.here.answered(&kind, decision);
            return Some(match decision {
                Decision::Allow | Decision::AllowAlways | Decision::AllowFor(_) => match self.here.verdict(&call.tool, &call.input) {
                    Verdict::Runs => Next::Runs(call),
                    Verdict::Refused(reason) => Next::Refused(call.id, reason),
                    Verdict::Asks => Next::Refused(call.id, DENIED.to_owned()),
                },
                Decision::DenyWith(reason) => Next::Refused(call.id, reason.clone()),
                _ => Next::Refused(call.id, DENIED.to_owned()),
            });
        }
        if let Some(kind) = state.asks.remove(ask) {
            drop(state);
            self.here.answered(&kind, decision);
            return None;
        }
        ask.starts_with(ASKED_HERE).then_some(Next::Nothing)
    }
}

#[cfg(test)]
mod tests {
    use app::Model;
    use domain::{PermissionMode, PromptRequest};
    use serde_json::json;

    use super::*;

    fn lent(mode: PermissionMode) -> (Lent, RunId, tempfile::TempDir) {
        let folder = tempfile::tempdir().expect("folder");
        let lent = Lent::of(Here::at(&folder.path().canonicalize().expect("real")).expect("here"));
        let run = RunId::new();
        let mut request = PromptRequest::plain("/x".into(), "oi", Model::new("m", "M"));
        request.policy.permission = mode;
        assert_eq!(lent.sending(&ClientCommand::SubmitPrompt { run, request }), None);
        (lent, run, folder)
    }

    fn call(id: u64) -> ServerEvent {
        ServerEvent::Call { call: id, tool: "Bash".into(), input: json!({ "command": "touch a" }) }
    }

    #[test]
    fn a_call_runs_is_refused_or_is_asked_about_here_as_the_mode_says() {
        let (auto, ..) = lent(PermissionMode::Auto);
        assert!(matches!(auto.heard(call(1)), Next::Runs(_)));
        let (plan, ..) = lent(PermissionMode::Plan);
        assert!(matches!(plan.heard(call(1)), Next::Refused(1, _)));
        let (ask, run, _folder) = lent(PermissionMode::Ask);
        let Next::Told(told) = ask.heard(call(1)) else { panic!("it asks") };
        let ServerEvent::Run { run: of, event: EngineEvent::Asked(shown) } = *told else { panic!("a question") };
        assert_eq!((of, shown.id.0.as_str()), (run, "here-1"));
        let answer = |decision| ClientCommand::AnswerAsk { run, ask: AskId("here-1".into()), decision };
        assert!(matches!(ask.sending(&answer(Decision::Allow)), Some(Next::Runs(_))), "the answer never leaves");
        assert!(matches!(ask.heard(call(2)), Next::Told(_)), "one answer, one call");
        let denied = ClientCommand::AnswerAsk { run, ask: AskId("here-2".into()), decision: Decision::Deny };
        assert!(matches!(ask.sending(&denied), Some(Next::Refused(2, _))));
    }

    #[test]
    fn an_answer_to_the_server_s_question_counts_for_that_very_command_and_goes_on_to_it() {
        let (ask, run, _folder) = lent(PermissionMode::Ask);
        let asked = |subject: &str| ServerEvent::Run {
            run,
            event: EngineEvent::Asked(AgentAsk { id: AskId("s1".into()), kind: AskKind::permission("Bash", subject, true) }),
        };
        let allow = ClientCommand::AnswerAsk { run, ask: AskId("s1".into()), decision: Decision::Allow };
        ask.heard(asked("ls"));
        assert_eq!(ask.sending(&allow), None);
        assert!(matches!(ask.heard(call(1)), Next::Told(_)), "another command is not what was allowed");
        ask.heard(asked("touch a"));
        assert_eq!(ask.sending(&allow), None);
        assert!(matches!(ask.heard(call(2)), Next::Runs(_)));
    }

    #[test]
    fn a_call_the_server_gave_up_on_takes_its_question_back() {
        let (ask, run, _folder) = lent(PermissionMode::Ask);
        ask.heard(call(1));
        let withdrawn = ask.heard(ServerEvent::CallStopped { call: 1 });
        let gone = ServerEvent::Run { run, event: EngineEvent::AskWithdrawn(AskId("here-1".into())) };
        assert_eq!(withdrawn, Next::Told(Box::new(gone)));
        let late = ClientCommand::AnswerAsk { run, ask: AskId("here-1".into()), decision: Decision::Allow };
        assert_eq!(ask.sending(&late), Some(Next::Nothing));
    }
}
