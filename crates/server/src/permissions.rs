mod shelf;
mod store;

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use domain::permission::allowed::Change;
use domain::permission::{Allowed, Clock, Grant, Rule, Source, Via, allowed};
use serde_json::{Value, json};
use ::store::Store;

pub use self::store::kept;
use self::store::{changed, problem, seeded, set_problem};
use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::Ctx;

#[derive(Debug)]
pub struct Wall(pub Arc<dyn connectors::Clock>);

impl Clock for Wall {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.0.now().as_millisecond()).unwrap_or_default()
    }
}

pub fn install(store: Arc<Store>, clock: Arc<dyn Clock>) {
    set_problem(seeded(&store, clock.now_ms()).problem);
    allowed::install_shelf(Arc::new(shelf::StoredShelf::new(store, Arc::clone(&clock))), clock);
}

fn now() -> u64 {
    allowed::now().unwrap_or_default()
}

fn listed(allowed: &Allowed, now: u64) -> Value {
    json!({ "grants": allowed.current(now), "problem": problem(), "version": version(allowed) })
}

fn version(allowed: &Allowed) -> String {
    let text = serde_json::to_string(allowed).unwrap_or_default();
    platform::crypto::hex(&platform::crypto::sha256(text.as_bytes()))
}

fn overtaken() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "overtaken",
        said(
            "Someone else changed this list. Check it and save again.",
            "Otra persona cambió esta lista. Revísala y guarda de nuevo.",
            "Outra pessoa mudou esta lista. Confira e salve de novo.",
        ),
    )
}

fn settled(store: &Store, now: u64, mended: bool, apply: Change<'_>) -> ApiResult<Allowed> {
    match allowed::settle(mended, apply) {
        Some(allowed) => Ok(allowed),
        None => Ok(changed(store, now, mended, Vec::new(), apply)?.allowed),
    }
}

fn current(store: &Store) -> Allowed {
    allowed::everything().unwrap_or_else(|| kept(store))
}

fn stamped(rules: Vec<Rule>, before: &Allowed, now: u64) -> Vec<Rule> {
    rules
        .into_iter()
        .map(|rule| match before.rules().iter().find(|known| known.same(&rule)) {
            None => Rule { source: Some(Source::new(Via::Settings, now)), ..rule },
            Some(known) => Rule {
                source: known.source.clone(),
                expires_at: rule.expires_at.or(known.expires_at),
                ..rule
            },
        })
        .collect()
}

fn refused_loose(rules: &[Rule]) -> ApiResult<()> {
    let Some(loose) = rules.iter().find(|rule| rule.loose()) else { return Ok(()) };
    let value = match &loose.grant {
        Grant::Command(value) | Grant::Site(value) | Grant::Tool(value) => value.trim().to_owned(),
    };
    Err(ApiError::bad(said(
        format!("{value} would allow everything; name the commands or sites, or deny it instead."),
        format!("{value} permitiría todo; nombra los comandos o sitios, o deniégalo."),
        format!("{value} liberaria tudo; nomeie os comandos ou sites, ou negue."),
    )))
}

pub fn replaced(store: &Store, body: &Value, now: u64) -> ApiResult<Allowed> {
    let grants = serde_json::from_value::<Vec<Rule>>(body["grants"].clone()).map_err(|_| {
        ApiError::bad(said(
            "Send grants as a list of { kind: command | site | tool, value, behavior: allow | ask | deny }.",
            "Envía grants como una lista de { kind: command | site | tool, value, behavior: allow | ask | deny }.",
            "Envie grants como uma lista de { kind: command | site | tool, value, behavior: allow | ask | deny }.",
        ))
    })?;
    refused_loose(&grants)?;
    let seen = body["version"].as_str().map(str::to_owned);
    let mut late = false;
    let left = settled(store, now, true, &mut |kept| {
        late = seen.as_ref().is_some_and(|seen| *seen != version(kept));
        if !late {
            *kept = Allowed::of(stamped(grants.clone(), kept, now));
        }
        !late
    })?;
    if late {
        return Err(overtaken());
    }
    set_problem(None);
    Ok(left)
}

pub fn revoked(store: &Store, body: &Value, now: u64) -> ApiResult<Allowed> {
    let rule = serde_json::from_value::<Rule>(body.clone()).map_err(|_| {
        ApiError::bad(said(
            "Send the grant to revoke as { kind, value, scope }.",
            "Envía el permiso a revocar como { kind, value, scope }.",
            "Envie a permissão a revogar como { kind, value, scope }.",
        ))
    })?;
    settled(store, now, false, &mut |kept| {
        kept.revoke(&rule);
        true
    })
}

pub async fn revoke(State(ctx): State<Ctx>, Json(body): Json<Value>) -> ApiResult<Response> {
    let now = now();
    let left = revoked(&ctx.backend.store, &body, now)?;
    Ok(reply(listed(&left, now)))
}

pub async fn get(State(ctx): State<Ctx>) -> Json<Value> {
    Json(listed(&current(&ctx.backend.store), now()))
}

pub async fn put(State(ctx): State<Ctx>, Json(body): Json<Value>) -> ApiResult<Response> {
    let now = now();
    let saved = replaced(&ctx.backend.store, &body, now)?;
    Ok(reply(listed(&saved, now)))
}

#[cfg(test)]
#[path = "permissions/handler_tests.rs"]
mod tests;
