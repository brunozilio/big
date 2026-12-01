use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::Path;

use axum::Extension;
use axum::extract::State;
use axum::response::Response;
use domain::catalog::Listed;
use domain::principal::Principal;
use serde_json::{Value, json};
use store::ownership::{SESSION, TERMINAL};

use crate::error::{ApiError, ApiResult, json as reply};
use crate::marks::iso;
use crate::scope;
use crate::state::{Ctx, Shared};

const MOST: usize = 50;

pub fn begun(shared: &Shared, owner: &str, session: &str) {
    let store = &shared.backend.store;
    let known = store.recorded_owner(SESSION, session).ok().flatten();
    if known.is_some() {
        return;
    }
    let kept = store.set_owner(SESSION, session, owner).and_then(|()| store.set_owner(TERMINAL, session, owner));
    if let Err(error) = kept {
        tracing::warn!(%error, "the owner of a conversation could not be kept");
    }
}

fn unclaimed(shared: &Shared, row: &Listed, folder: Option<&Path>) -> bool {
    let here = folder.is_some_and(|folder| !scope::shared_mode() && row.cwd == folder);
    here && shared.backend.store.recorded_owner(SESSION, &row.session.0).is_ok_and(|owner| owner.is_none())
}

pub fn of(shared: &Shared, person: &Principal, folder: Option<&Path>) -> ApiResult<Vec<Listed>> {
    let mine: HashSet<String> = shared.backend.store.recorded_ids(TERMINAL, person.owner())?;
    let rows = shared.backend.client.sessions().map_err(ApiError::failed)?;
    let kept = rows.into_iter().filter(|row| mine.contains(&row.session.0) || unclaimed(shared, row, folder));
    let mut kept: Vec<Listed> = kept.collect();
    kept.sort_by_key(|row| Reverse(row.updated));
    kept.truncate(MOST);
    for row in &mut kept {
        row.title = Some(crate::sessions::title(shared, &row.session.0).unwrap_or_default());
    }
    kept.retain(|row| row.title.as_ref().is_some_and(|title| !title.is_empty()));
    Ok(kept)
}

fn shown(row: &Listed) -> Value {
    let at = i64::try_from(row.updated.saturating_mul(1000)).unwrap_or(i64::MAX);
    json!({
        "id": row.session.0, "title": row.title, "folder": row.cwd.to_string_lossy(),
        "updatedAt": iso(at), "status": row.status,
    })
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let found = crate::sessions::blocking(move || of(&ctx, &person, None)).await?;
    Ok(reply(json!(found.iter().map(shown).collect::<Vec<_>>())))
}
