use std::sync::Arc;

use app::{ClientCommand, SessionId};
use domain::memory::MemoryBrief;
use domain::principal::Principal;
use domain::{ModelOption, PromptRequest};

use super::line::Line;
use crate::error::{ApiError, ApiResult, said};
use crate::scope;
use crate::state::Shared;

fn refused() -> ApiError {
    ApiError::bad(said(
        "The terminal cannot do this here.",
        "La terminal no puede hacer esto aquí.",
        "O terminal não pode fazer isso aqui.",
    ))
}

fn no_session() -> ApiError {
    ApiError::missing(said("There is no such conversation.", "No existe esa conversación.", "Não há essa conversa."))
}

fn answering() -> ApiError {
    ApiError::busy(said(
        "This conversation is still answering on the screen.",
        "Esta conversación todavía está respondiendo en la pantalla.",
        "Esta conversa ainda está respondendo na tela.",
    ))
}

fn another_place() -> ApiError {
    ApiError::busy(said(
        "This conversation works in another folder.",
        "Esta conversación trabaja en otra carpeta.",
        "Esta conversa trabalha em outra pasta.",
    ))
}

fn no_model() -> ApiError {
    ApiError::bad(said(
        "No connected provider serves this model.",
        "Ningún proveedor conectado ofrece este modelo.",
        "Nenhum provedor conectado oferece este modelo.",
    ))
}

fn no_agent() -> ApiError {
    ApiError::bad(said("There is no such agent.", "No existe ese agente.", "Não há esse agente."))
}

pub fn model(shared: &Shared, wanted: &str) -> ApiResult<ModelOption> {
    let known = |models: Vec<ModelOption>| models.into_iter().find(|model| model.id == wanted);
    let remembered = shared.backend.engine.as_ref().map(|engine| engine.remembered()).unwrap_or_default();
    match known(remembered) {
        Some(model) => Ok(model),
        None => known(crate::models::known(shared)?).ok_or_else(no_model),
    }
}

pub fn visible(shared: &Shared, person: &Principal, session: &SessionId) -> ApiResult<std::path::PathBuf> {
    let found = crate::sessions::folder(shared, crate::sessions::valid(&session.0)?).map_err(|_| no_session())?;
    if !scope::shared_mode() {
        return Ok(found);
    }
    let owner = scope::session_owner(shared, &session.0).ok_or_else(no_session)?;
    if scope::may_see(shared, person, &owner)? { Ok(found) } else { Err(no_session()) }
}

fn prompt(shared: &Shared, person: &Principal, line: &Arc<Line>, sent: PromptRequest) -> ApiResult<PromptRequest> {
    let model = model(shared, &sent.session.model.id)?;
    let mut made = PromptRequest::plain(line.folder.clone(), String::new(), model);
    made.prompt = sent.prompt;
    made.session.effort = sent.session.effort;
    made.session.command = sent.session.command;
    made.session.fork = sent.session.fork;
    made.session.add_dirs.clone_from(&line.more);
    made.session.read_dirs.clone_from(&line.read);
    if let Some(session) = sent.session.resume {
        made.session.cwd = visible(shared, person, &session)?;
        if !super::conversations::same_place(shared, line, &session.0)? {
            return Err(another_place());
        }
        if shared.chats.running(&session.0) {
            return Err(answering());
        }
        crate::supply::turn_begins(&shared.backend.store, &session.0, true)?;
        made.session.resume = Some(session);
    }
    for folder in std::iter::once(&made.session.cwd).chain(&line.more) {
        line.stay(folder, || crate::sessions::staying(shared, folder, person.owner()))?;
    }
    if let Some(agent) = sent.session.agent {
        made.session.agent = Some(crate::headless::content_agent(&line.folder, &agent.name).ok_or_else(no_agent)?);
    }
    let owner = person.owner();
    made.session.output_style = shared.backend.store.output_style_for(owner);
    made.session.language = shared.backend.store.language_for(owner).ok();
    made.session.append_system = line.moved(&shared.backend.data);
    if let Some(lent) = &line.lent {
        let moved = made.session.append_system.take().map(|moved| format!("\n\n{moved}")).unwrap_or_default();
        made.session.append_system = Some(format!("{}{moved}", lent.told()));
        made.host.credentials.computer = super::computer::of(line);
    }
    made.policy.permission = sent.policy.permission;
    made.host.memory = sent.host.memory.map(|_| MemoryBrief::new(None));
    made.host.owner = Some(owner.to_owned());
    made.host.circle = shared.backend.store.circle_of(owner)?;
    made.host.reach = scope::viewer_of(shared, Some(owner))?.reach;
    Ok(made)
}

pub fn admitted(shared: &Shared, person: &Principal, line: &Arc<Line>, command: ClientCommand) -> ApiResult<ClientCommand> {
    Ok(match command {
        ClientCommand::SubmitPrompt { run, request } => {
            ClientCommand::SubmitPrompt { run, request: prompt(shared, person, line, request)? }
        }
        ClientCommand::SessionHistory { session, .. } => {
            ClientCommand::SessionHistory { cwd: visible(shared, person, &session)?, session }
        }
        ClientCommand::SessionHistorySince { session, known, .. } => {
            ClientCommand::SessionHistorySince { cwd: visible(shared, person, &session)?, session, known }
        }
        ClientCommand::Skills { .. } => ClientCommand::Skills { cwd: line.folder.clone() },
        ClientCommand::Warm { model: wanted } => ClientCommand::Warm { model: model(shared, &wanted.id)? },
        ClientCommand::CancelRun { .. }
        | ClientCommand::AnswerAsk { .. }
        | ClientCommand::SteerRun { .. }
        | ClientCommand::TellRun { .. }
        | ClientCommand::ListModels
        | ClientCommand::CancelRequest { .. }
        | ClientCommand::BackgroundJobs
        | ClientCommand::StopBackground { .. } => command,
        ClientCommand::ListSessions
        | ClientCommand::ListProviders
        | ClientCommand::SignInProvider { .. }
        | ClientCommand::ConnectProvider { .. }
        | ClientCommand::DisconnectProvider { .. }
        | ClientCommand::RemoveProviderAccount { .. } => return Err(refused()),
    })
}
