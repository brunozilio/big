use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use domain::catalog::Listed;
use domain::principal::Principal;
use serde_json::json;
use store::Application;
use store::ownership::{COMPUTER, SESSION, TERMINAL};

use super::line::Line;
use crate::error::{ApiError, ApiResult};
use crate::scope;
use crate::state::Shared;

const MOST: usize = 50;
const MOST_TITLE: usize = 120;

pub fn begun(shared: &Arc<Shared>, line: &Line, session: &str) {
    let store = &shared.backend.store;
    let known = store.recorded_owner(SESSION, session).ok().flatten();
    if known.is_some() {
        return;
    }
    let owner = line.owner.as_str();
    let lent = line.lent.as_ref().map_or(Ok(()), |lent| store.set_owner(COMPUTER, session, &lent.label()));
    let kept = lent.and_then(|()| store.set_owner(SESSION, session, owner));
    let kept = kept.and_then(|()| store.set_owner(TERMINAL, session, owner));
    if let Err(error) = kept {
        tracing::warn!(%error, "the owner of a conversation could not be kept");
    }
    if let Err(error) = kept_as_item(shared, line, session) {
        tracing::warn!(error = %error.message, "a conversation of the terminal could not be kept as an item");
    }
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default().chars().take(MOST_TITLE).collect()
}

fn application_of(shared: &Shared, line: &Line) -> Option<Application> {
    let known = shared.backend.store.applications().ok()?;
    if let Some(chosen) = &line.application {
        return known.into_iter().find(|application| &application.id == chosen);
    }
    let here = |directory: &str| !directory.trim().is_empty() && line.folder.starts_with(directory);
    let within = |application: &Application| application.repositories.iter().any(|found| here(&found.directory));
    (!scope::shared_mode()).then(|| known.into_iter().find(within)).flatten()
}

fn kept_as_item(shared: &Shared, line: &Line, session: &str) -> ApiResult<()> {
    let application = application_of(shared, line);
    let within = crate::items::within(application.as_ref().map(|application| application.id.as_str()));
    let Some(workflow) = shared.backend.orchestrator.aside_workflow(&within) else { return Ok(()) };
    let text = line.opening(session);
    let mut input = json!({
        "title": first_line(&text), "text": text, "description": text, "session": session,
        "creator": line.owner, "sources": [], "attachments": [],
        "language": shared.backend.store.language_for(&line.owner)?.code(),
    });
    if let Some(application) = &application {
        input["application"] = crate::applications::snapshot(shared, application)?;
    }
    shared.backend.orchestrator.create_item(&workflow, input)?;
    Ok(())
}

fn unclaimed(shared: &Shared, row: &Listed, folder: Option<&Path>) -> bool {
    let here = folder.is_some_and(|folder| !scope::shared_mode() && row.cwd == folder);
    here && shared.backend.store.recorded_owner(SESSION, &row.session.0).is_ok_and(|owner| owner.is_none())
}

pub fn computer_of(shared: &Shared, session: &str) -> ApiResult<Option<String>> {
    Ok(shared.backend.store.recorded_owner(COMPUTER, session)?)
}

pub fn same_place(shared: &Shared, line: &Line, session: &str) -> ApiResult<bool> {
    Ok(computer_of(shared, session)? == line.lent.as_ref().map(super::computer::Lent::label))
}

pub fn of(shared: &Shared, person: &Principal, line: &Line) -> ApiResult<Vec<Listed>> {
    let folder = Some(line.folder.as_path());
    let mine: HashSet<String> = shared.backend.store.recorded_ids(TERMINAL, person.owner())?;
    let rows = shared.backend.client.sessions().map_err(ApiError::failed)?;
    let kept = rows.into_iter().filter(|row| mine.contains(&row.session.0) || unclaimed(shared, row, folder));
    let mut kept: Vec<Listed> = kept.collect();
    kept.sort_by_key(|row| Reverse(row.updated));
    kept.retain(|row| same_place(shared, line, &row.session.0).unwrap_or(false));
    kept.truncate(MOST);
    for row in &mut kept {
        row.title = Some(crate::sessions::title(shared, &row.session.0).unwrap_or_default());
    }
    kept.retain(|row| row.title.as_ref().is_some_and(|title| !title.is_empty()));
    Ok(kept)
}
