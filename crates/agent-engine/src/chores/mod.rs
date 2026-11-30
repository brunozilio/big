mod clean;

use domain::{ChoreAnswer, SessionCommand};
use platform::Stop;

use self::clean::field;
pub use self::clean::{clean_suggestion, clean_title, conversation_text, kebab, spoken, work_text};
use crate::model::{BlockingTurn, ModelApi, ModelError, TurnRequest};
use crate::transcript::{Block, Message};

pub fn answer(
    command: SessionCommand,
    api: &dyn ModelApi,
    template: &TurnRequest,
    asked: &domain::request::Prompt,
    history: &[Message],
    stop: &Stop,
    said: &mut (dyn FnMut(String) + Send),
) -> Result<Option<ChoreAnswer>, ModelError> {
    let prompt = asked.text.as_str();
    Ok(match command {
        SessionCommand::Title => title(api, template, prompt, stop)?.map(ChoreAnswer::Title),
        SessionCommand::Suggest => suggestion(api, template, history, stop)?.map(ChoreAnswer::Suggestion),
        SessionCommand::Recap => recap(api, template, history, stop)?.map(ChoreAnswer::Recap),
        SessionCommand::Side => Some(ChoreAnswer::Side(side_answer(api, template, history, prompt, stop)?)),
        SessionCommand::Rename => branch_name(prompt, history).map(|name| ChoreAnswer::Title(spoken(&name))),
        SessionCommand::Learn => lesson(api, template, history, prompt, stop)?.map(ChoreAnswer::Learned),
        SessionCommand::Permissions => Some(ChoreAnswer::Permissions(permissions(api, template, prompt, stop)?)),
        SessionCommand::Answer => Some(ChoreAnswer::Answer(plain_answer(api, template, asked, stop, said)?)),
        SessionCommand::MeasureContext
        | SessionCommand::Compact
        | SessionCommand::Rewind(_)
        | SessionCommand::Branch(_) => None,
    })
}

const RECAP_TAIL: usize = 12_000;
const SUGGEST_TAIL: usize = 6_000;

fn ask(
    api: &dyn ModelApi,
    template: &TurnRequest,
    system: String,
    messages: Vec<Message>,
    max_tokens: u32,
    stop: &Stop,
) -> Result<String, ModelError> {
    let request = TurnRequest {
        system,
        messages,
        tools: Vec::new(),
        max_tokens: template.max_tokens.min(max_tokens),
        ..template.clone()
    };
    Ok(api.turn_blocking(&request, &mut |_| {}, stop.token())?.message.text())
}

pub fn title(
    api: &dyn ModelApi,
    template: &TurnRequest,
    prompt: &str,
    stop: &Stop,
) -> Result<Option<String>, ModelError> {
    let message = Message::user(format!("<session>\n{}\n</session>", prompt.trim()));
    let answer = ask(api, template, crate::prompt::text("chore-title"), vec![message], 200, stop)?;
    Ok(clean_title(&field(&answer, "title")))
}

pub fn branch_name(title: &str, history: &[Message]) -> Option<String> {
    let opening = || history.iter().find(|message| message.role == crate::transcript::Role::User).map(Message::text);
    let source = Some(title.to_owned()).filter(|title| !title.trim().is_empty()).or_else(opening)?;
    domain::workflow::slug(&source)
}

fn later(template: &TurnRequest) -> TurnRequest {
    TurnRequest { intent: crate::model::Intent::LATER, ..template.clone() }
}

pub fn recap(
    api: &dyn ModelApi,
    template: &TurnRequest,
    history: &[Message],
    stop: &Stop,
) -> Result<Option<String>, ModelError> {
    let message = Message::user(format!("<conversation>\n{}\n</conversation>", conversation_text(history, RECAP_TAIL)));
    let answer = ask(api, &later(template), crate::prompt::text("chore-recap"), vec![message], 300, stop)?;
    let answer = answer.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok((!answer.is_empty()).then_some(answer))
}

pub fn suggestion(
    api: &dyn ModelApi,
    template: &TurnRequest,
    history: &[Message],
    stop: &Stop,
) -> Result<Option<String>, ModelError> {
    let message = Message::user(format!("<conversation>\n{}\n</conversation>", work_text(history, SUGGEST_TAIL)));
    let answer = ask(api, template, crate::prompt::text("chore-suggest"), vec![message], 60, stop)?;
    Ok(clean_suggestion(&answer))
}

pub fn lesson(
    api: &dyn ModelApi,
    template: &TurnRequest,
    history: &[Message],
    signals: &str,
    stop: &Stop,
) -> Result<Option<domain::learning::Proposal>, ModelError> {
    let mut messages = history.to_vec();
    while messages.last().is_some_and(|message| message.tool_uses().next().is_some()) {
        messages.pop();
    }
    messages.push(Message::user(format!("{signals}\n\n{}", crate::prompt::text("chore-learn"))));
    let answer = ask(api, &later(template), template.system.clone(), messages, 600, stop)?;
    Ok(domain::learning::parse(&answer))
}

pub fn permissions(
    api: &dyn ModelApi,
    template: &TurnRequest,
    evidence: &str,
    stop: &Stop,
) -> Result<Vec<domain::permission::Suggested>, ModelError> {
    let message = Message::user(format!("<evidence>\n{}\n</evidence>", evidence.trim()));
    let answer = ask(api, template, crate::prompt::text("chore-permissions"), vec![message], 2000, stop)?;
    Ok(domain::permission::parse_suggestions(&answer, crate::policy_gate::starting().runners()))
}

pub fn plain_answer(
    api: &dyn ModelApi,
    template: &TurnRequest,
    asked: &domain::request::Prompt,
    stop: &Stop,
    said: &mut (dyn FnMut(String) + Send),
) -> Result<String, ModelError> {
    let mut message = Message::user(asked.text.trim().to_owned());
    message.blocks.splice(0..0, asked.images.iter().cloned().map(Block::Image));
    let turn = TurnRequest {
        system: crate::prompt::text("chore-answer"),
        messages: vec![message],
        tools: Vec::new(),
        ..template.clone()
    };
    let mut heard = |delta: crate::model::Delta| {
        if let crate::model::Delta::Text(piece) = delta {
            said(piece);
        }
    };
    let answer = api.turn_blocking(&turn, &mut heard, stop.token())?.message.text();
    if answer.trim().is_empty() {
        return Err(ModelError::Provider("the model gave no answer".into()));
    }
    Ok(answer.trim().to_owned())
}

pub fn side_answer(
    api: &dyn ModelApi,
    template: &TurnRequest,
    history: &[Message],
    question: &str,
    stop: &Stop,
) -> Result<String, ModelError> {
    let mut messages = history.to_vec();
    while messages.last().is_some_and(|message| message.tool_uses().next().is_some()) {
        messages.pop();
    }
    messages.push(Message::user(format!("{}\n{}", crate::prompt::text("chore-side"), question.trim())));
    let answer = ask(api, template, template.system.clone(), messages, 4096, stop)?;
    if answer.trim().is_empty() {
        return Err(ModelError::Provider("the model gave no answer".into()));
    }
    Ok(answer.trim().to_owned())
}

#[cfg(test)]
mod tests;
