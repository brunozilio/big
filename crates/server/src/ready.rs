use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::http::header::CACHE_CONTROL;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};

use crate::drain::Work;
use crate::state::Ctx;

pub const LIVE: &str = "/livez";
pub const READY: &str = "/readyz";
const DATABASE_EVERY: Duration = Duration::from_secs(2);
const STORAGE_EVERY: Duration = Duration::from_secs(30);
const STORAGE_AGAIN: Duration = Duration::from_secs(5);
const ANSWERS_WITHIN: Duration = Duration::from_secs(3);
const PROBE: &str = "attachments/";

#[derive(Debug, Clone, Copy)]
struct Looked {
    at: Instant,
    fine: bool,
}

#[derive(Debug, Default)]
pub struct Seen {
    database: Mutex<Option<Looked>>,
    storage: Mutex<Option<Looked>>,
    stored: AtomicBool,
}

impl Seen {
    fn storage_enough(&self, fine: bool) -> bool {
        self.stored.fetch_or(fine, Ordering::SeqCst) || fine
    }
}

fn known(seen: &Mutex<Option<Looked>>, lasts: impl Fn(bool) -> Duration) -> Option<bool> {
    let looked = (*seen.lock().unwrap_or_else(PoisonError::into_inner))?;
    (looked.at.elapsed() < lasts(looked.fine)).then_some(looked.fine)
}

fn keep(seen: &Mutex<Option<Looked>>, fine: bool) -> bool {
    *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(Looked { at: Instant::now(), fine });
    fine
}

async fn within(work: impl FnOnce() -> bool + Send + 'static) -> bool {
    matches!(tokio::time::timeout(ANSWERS_WITHIN, tokio::task::spawn_blocking(work)).await, Ok(Ok(true)))
}

async fn database(ctx: &Ctx) -> bool {
    if let Some(fine) = known(&ctx.ready.database, |_| DATABASE_EVERY) {
        return fine;
    }
    let asked = Arc::clone(ctx);
    let answers = move || {
        let one = asked.backend.store.database().read(|conn| conn.one::<i64>("SELECT CAST(1 AS BIGINT)", &[]));
        one.is_ok_and(|one| one == Some(1))
    };
    keep(&ctx.ready.database, within(answers).await)
}

async fn storage(ctx: &Ctx) -> bool {
    if !ctx.backend.objects.shared() {
        return !ctx.backend.store.shared();
    }
    if let Some(fine) = known(&ctx.ready.storage, |fine| if fine { STORAGE_EVERY } else { STORAGE_AGAIN }) {
        return fine;
    }
    let objects = ctx.backend.objects.clone();
    let answers = move || objects.now().list(PROBE, None, 1).is_ok();
    keep(&ctx.ready.storage, within(answers).await)
}

fn known_here(ctx: &Ctx, headers: &HeaderMap, database: bool) -> bool {
    let asks_database = crate::scope::shared_mode() && !ctx.backend.peers.verified(headers);
    (database || !asks_database) && matches!(crate::auth::session::person(ctx, headers), Ok(Some(_)))
        || ctx.backend.peers.verified(headers)
}

async fn checks(ctx: &Ctx) -> (bool, Value) {
    let (database, storage) = tokio::join!(database(ctx), storage(ctx));
    let (content, draining) = (connectors::content_installed(), ctx.drain.began());
    let secrets = !ctx.backend.store.shared() || ctx.backend.client.keeps_secrets();
    let stored = ctx.ready.storage_enough(storage);
    let ready = database && stored && content && secrets && !draining;
    let told = json!({ "ready": ready, "database": database, "storage": storage, "secrets": secrets, "content": content, "content_behind": crate::supply::behind().is_some(), "draining": draining });
    (ready, told)
}

async fn ready(State(ctx): State<Ctx>, headers: HeaderMap) -> Response {
    let (ready, mut told) = checks(&ctx).await;
    let (looked, database) = (Arc::clone(&ctx), told["database"] == true);
    let work = tokio::task::spawn_blocking(move || {
        known_here(&looked, &headers, database).then(|| Work::of(&looked))
    });
    match work.await.ok().flatten() {
        Some(work) => told["work"] = json!(work),
        None => told = json!({ "ready": ready }),
    }
    let status = if ready { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (status, [(CACHE_CONTROL, "no-store")], Json(told)).into_response()
}

async fn live() -> Response {
    ([(CACHE_CONTROL, "no-store")], Json(json!({ "live": true }))).into_response()
}

pub fn routes() -> Router<Ctx> {
    Router::new().route(LIVE, get(live)).route(READY, get(ready))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storage_that_goes_away_later_takes_no_server_out_and_one_never_reached_does() {
        let seen = Seen::default();
        assert!(!seen.storage_enough(false));
        assert!(seen.storage_enough(true));
        assert!(seen.storage_enough(false));
    }
}
