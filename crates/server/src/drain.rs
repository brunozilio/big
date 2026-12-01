use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::CONNECTION;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use tokio::sync::watch;

use crate::error::{ApiError, said};
use crate::state::{Ctx, Shared};

const LOOKED_EVERY: Duration = Duration::from_millis(100);
const ENDS_WITHIN: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct Drain {
    began: watch::Sender<bool>,
    left: AtomicBool,
}

impl Default for Drain {
    fn default() -> Self {
        Drain { began: watch::channel(false).0, left: AtomicBool::new(false) }
    }
}

impl Drain {
    pub fn began(&self) -> bool {
        *self.began.borrow()
    }

    pub fn beginning(&self) -> watch::Receiver<bool> {
        self.began.subscribe()
    }

    pub fn begin(&self) {
        self.began.send_replace(true);
    }

    pub fn left(&self) -> bool {
        self.left.load(Ordering::SeqCst)
    }

    pub fn leave(&self) {
        self.left.store(true, Ordering::SeqCst);
    }

    pub fn ending(&self, response: Response) -> Response {
        let mut began = self.began.subscribe();
        let ended = async move {
            if began.wait_for(|began| *began).await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        let (parts, body) = response.into_parts();
        Response::from_parts(parts, Body::from_stream(body.into_data_stream().take_until(Box::pin(ended))))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Work {
    pub chats: usize,
    pub answering: usize,
    pub terminals: usize,
    pub items: usize,
    pub background: usize,
}

impl Work {
    pub fn of(shared: &Shared) -> Work {
        Work {
            chats: shared.chats.count(),
            answering: shared.backend.client.answering(),
            terminals: shared.lines.working(),
            items: match shared.backend.peers.together() {
                Some(together) => together.store.working_here().unwrap_or(0),
                None => 0,
            },
            background: shared.chats.background(),
        }
    }

    pub fn total(self) -> usize {
        self.answering.max(self.chats + self.items) + self.terminals + self.background
    }

    pub fn done(self) -> bool {
        self.chats == 0 && self.answering == 0 && self.terminals == 0 && self.items == 0
    }
}

fn starts(method: &Method, path: &str) -> bool {
    if *method != Method::POST {
        return false;
    }
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    matches!(
        parts.as_slice(),
        ["api", "items" | "terminal" | "btw"]
            | ["api", "items", _, "rerun"]
            | ["api", "sessions", _, "messages" | "side"]
            | ["api", "cli", "runs"]
            | ["api", "connections", _, "start"]
            | ["api", "library", "assist"]
            | ["api", "permissions", "discover"]
    )
}

fn continues(ctx: &Ctx, path: &str) -> bool {
    let session = path.strip_prefix("/api/sessions/").and_then(|rest| rest.strip_suffix("/messages"));
    session.is_some_and(|session| {
        let held = || ctx.backend.peers.together().map(|together| together.answering(session));
        ctx.chats.running(session) || matches!(held(), Some(Ok(crate::peers::At::Here)))
    })
}

fn stopping() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "draining",
        said(
            "This server is stopping. Try again in a moment.",
            "Este servidor se está deteniendo. Inténtalo de nuevo en un momento.",
            "Este servidor está parando. Tente de novo em instantes.",
        ),
    )
}

pub async fn refused(State(ctx): State<Ctx>, request: Request, next: Next) -> Response {
    if !ctx.drain.began() {
        return next.run(request).await;
    }
    let path = request.uri().path();
    let refused = starts(request.method(), path) && !continues(&ctx, path);
    let streams = path == crate::browser_devices::STREAM;
    let leaves = refused && request.extensions().get::<crate::peers::Forwarded>().is_some();
    let mut response = if refused || streams { stopping().into_response() } else { next.run(request).await };
    response.headers_mut().insert(CONNECTION, HeaderValue::from_static("close"));
    if leaves {
        response.headers_mut().insert(crate::peers::LEAVES, HeaderValue::from_static("1"));
    }
    response
}

fn patience() -> Duration {
    Duration::from_secs(brand::coordination::DRAIN_SECONDS.trim().parse().unwrap_or(12))
}

async fn worked(ctx: &Ctx, within: Duration) -> bool {
    let give_up = Instant::now() + within;
    loop {
        let looked = Arc::clone(ctx);
        let look = move || {
            crate::peers::rested(&looked);
            Work::of(&looked)
        };
        let work = tokio::task::spawn_blocking(look).await.unwrap_or_default();
        if work.done() {
            return true;
        }
        if Instant::now() >= give_up {
            return false;
        }
        tokio::time::sleep(LOOKED_EVERY).await;
    }
}

pub async fn drained(ctx: &Ctx) {
    if ctx.backend.peers.together().is_none() {
        return;
    }
    let patience = patience();
    drain_within(ctx, patience).await;
}

fn linger() -> Duration {
    brand::coordination::LINGER_SECONDS.seconds(0..=60, 5)
}

async fn drain_within(ctx: &Ctx, patience: Duration) {
    let began = Instant::now();
    ctx.drain.begin();
    ctx.backend.orchestrator.adopt_no_more();
    let leaving = Arc::clone(ctx);
    let _ = tokio::task::spawn_blocking(move || {
        crate::peers::rested(&leaving);
        if let Some(together) = leaving.backend.peers.together() {
            together.leaving();
        }
    })
    .await;
    tracing::info!(seconds = patience.as_secs(), "this server takes no new work and finishes what it has");
    if !worked(ctx, patience).await {
        tracing::warn!(work = ?Work::of(ctx), "some work did not finish in time; it stops here and goes on elsewhere");
    }
    ctx.lines.close_all();
    ctx.chats.stop_all();
    let ((), ended) = tokio::join!(ctx.backend.orchestrator.stopped(), worked(ctx, ENDS_WITHIN));
    if !ended {
        tracing::warn!("some work did not stop in time; what it held lapses by itself");
    }
    tokio::time::sleep(linger().saturating_sub(began.elapsed())).await;
    ctx.drain.leave();
    let leaving = Arc::clone(ctx);
    let _ = tokio::task::spawn_blocking(move || {
        if ended {
            given_back(&leaving);
        }
        leaving.backend.peers.leave();
    })
    .await;
}

fn given_back(shared: &Shared) {
    let store = &shared.backend.store;
    if let Err(error) = store.release_claims_of(store.node()) {
        tracing::warn!(%error, "what this server did by itself was not given back; it lapses by itself");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_starts_work_is_refused_while_stopping_and_the_rest_is_not() {
        for path in [
            "/api/items",
            "/api/items/i/rerun",
            "/api/sessions/s/messages",
            "/api/terminal",
            "/api/cli/runs",
            "/api/connections/x/start",
        ] {
            assert!(starts(&Method::POST, path), "{path}");
            assert!(!starts(&Method::GET, path), "{path}");
        }
        for path in ["/api/sessions/s/stop", "/api/sessions/s/respond", "/api/terminal/l/commands", "/api/inbox/respond"] {
            assert!(!starts(&Method::POST, path), "{path}");
        }
    }

    #[tokio::test]
    async fn a_stream_ends_when_the_server_begins_to_stop_and_one_asked_for_later_ends_at_once() {
        let drain = Drain::default();
        let endless = || Response::new(Body::from_stream(futures_util::stream::pending::<Result<Vec<u8>, std::io::Error>>()));
        let open = drain.ending(endless());
        let reading = tokio::spawn(axum::body::to_bytes(open.into_body(), 10));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!reading.is_finished());
        drain.begin();
        let within = Duration::from_secs(5);
        assert!(tokio::time::timeout(within, reading).await.is_ok());
        let late = axum::body::to_bytes(drain.ending(endless()).into_body(), 10);
        assert!(tokio::time::timeout(within, late).await.is_ok());
    }
}
