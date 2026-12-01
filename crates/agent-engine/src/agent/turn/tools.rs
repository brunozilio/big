use domain::EngineEvent;
use domain::stuck::nudge;

use super::{Call, Next, TurnState};
use crate::agent::permission::plan_mode::HANDED_OFF;
use crate::agent::run::ThisRun;
use crate::agent::subagents::background::Spawn;
use crate::agent::{Agent, Ending};
use crate::model::ModelError;
use crate::tools::names;
use crate::transcript::{Block, Message, Role};

impl Agent<'_> {
    pub(super) fn run_tools<'env>(
        &'env self,
        turn: &mut TurnState<'_>,
        calls: &[Call],
        run: &ThisRun,
        spawn: Spawn<'_, 'env>,
    ) -> Result<Next, Ending> {
        let new_rules = self.pending_rules(calls);
        let mut results: Vec<Block> = self.results(calls, &new_rules, run, turn.history, spawn);
        if self.structured_output(calls, &results) {
            turn.structured = true;
        }
        if let Some(model) = self.help_when_stuck(calls, &mut results, run) {
            turn.fell_back = Some(model);
        }
        let steered = self.steered();
        let handed_off = steered.is_empty() && handed_off(calls, &results);
        results.extend(steered);
        results.extend(self.notices(turn.history));
        turn.history.push(Message { role: Role::User, blocks: results });
        if let Some(why) = self.workspace.tracking.refusals_stop() {
            return Err(Ending::Failed(ModelError::Provider(why)));
        }
        if handed_off {
            return Ok(Next::Done(Ok(std::mem::take(&mut turn.usage))));
        }
        Ok(Next::AskModel)
    }

    fn structured_output(&self, calls: &[Call], results: &[Block]) -> bool {
        let mut accepted = false;
        for ((_, name, input), result) in calls.iter().zip(results) {
            if name == names::STRUCTURED_OUTPUT && matches!(result, Block::ToolResult { is_error: false, .. }) {
                accepted = true;
                (self.emit)(EngineEvent::StructuredOutput(input["result"].clone()));
            }
        }
        accepted
    }

    fn help_when_stuck(&self, calls: &[Call], results: &mut [Block], run: &ThisRun) -> Option<String> {
        if !self.workspace.policy.escalation {
            return None;
        }
        let mut due = run.stuck.take_due();
        for ((_, name, input), result) in calls.iter().zip(results.iter()) {
            if matches!(result, Block::ToolResult { is_error: true, .. }) {
                due |= run.stuck.failed(name, input);
            } else {
                run.stuck.succeeded(name, input);
            }
        }
        if !due {
            return None;
        }
        let model = self.workspace.models.escalation.clone().filter(|model| *model != self.workspace.models.model.id)?;
        if let Some(why) = self.workspace.models.unmet(&model) {
            tracing::warn!(model, %why, "the escalation model does not meet the data policy; the model stays as it was");
            return None;
        }
        if let Some(Block::ToolResult { content, .. }) =
            results.iter_mut().rev().find(|block| matches!(block, Block::ToolResult { .. }))
        {
            content.push_str(&nudge(&model));
        }
        (self.emit)(EngineEvent::FellBack(model.clone()));
        Some(model)
    }

    pub(super) fn steered(&self) -> Vec<Block> {
        self.control
            .take_steered()
            .into_iter()
            .flat_map(|text| {
                (self.emit)(EngineEvent::Steered(text.clone()));
                let attached = crate::materials::arrived(self.workspace, &text).map(Block::Reminder);
                let told = Block::Text(format!("The user sent this message while you were working:\n{text}"));
                std::iter::once(told).chain(attached)
            })
            .collect()
    }

    fn notices(&self, history: &[Message]) -> Option<Block> {
        if self.depth > 0 {
            return None;
        }
        let client = self.workspace.credentials.client;
        let mut notices = crate::tools::inbox::take(client);
        if let Some(mailbox) = &self.workspace.services.mail {
            let seen = |id: &str| domain::mail::shown_in(history.iter().map(Message::text), id);
            notices.extend(mailbox.arrived(self.workspace, seen));
        }
        if notices.is_empty() {
            return None;
        }
        let message = domain::inbox::as_message(&notices);
        (self.emit)(EngineEvent::Notified(notices));
        Some(Block::Text(message))
    }
}

fn handed_off(calls: &[Call], results: &[Block]) -> bool {
    calls.iter().zip(results).any(|((_, name, _), result)| {
        name == names::EXIT_PLAN
            && matches!(result, Block::ToolResult { content, is_error: false, .. } if content == HANDED_OFF)
    })
}
