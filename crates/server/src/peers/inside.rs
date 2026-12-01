use std::time::Duration;

use axum::extract::{DefaultBodyLimit, State};
use axum::response::Response;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};

use super::proxy::MOST_BYTES;
use crate::error::{ApiResult, json as reply};
use crate::state::Ctx;

pub const VIEW: &str = "/api/peers/session";
pub const FLOW: &str = "/api/peers/flow";
pub const BROWSER: &str = "/api/peers/browser";

const MOST_WAIT: Duration = Duration::from_secs(600);

fn text<'a>(body: &'a Value, name: &str) -> &'a str {
    body[name].as_str().unwrap_or_default()
}

async fn view(State(ctx): State<Ctx>, Json(body): Json<Value>) -> ApiResult<Response> {
    let session = crate::sessions::valid(text(&body, "session"))?.to_owned();
    let seen = crate::sessions::blocking(move || crate::sessions::view_here(&ctx, &session)).await?;
    Ok(reply(seen))
}

async fn flow(State(ctx): State<Ctx>, Json(body): Json<Value>) -> ApiResult<Response> {
    Ok(reply(crate::sign_in::polled_here(&ctx, text(&body, "flow"), body["choice"].as_str()).await?))
}

fn waited(body: &Value) -> Duration {
    Duration::from_millis(body["wait"].as_u64().unwrap_or(0)).min(MOST_WAIT)
}

fn told(outcome: Result<Value, String>) -> Value {
    match outcome {
        Ok(result) => json!({ "result": result }),
        Err(error) => json!({ "error": error }),
    }
}

fn browsed(ctx: &Ctx, body: &Value) -> Value {
    let hub = &ctx.backend.browser;
    let device = text(body, "device");
    match text(body, "do") {
        "call" => told(hub.call_here(device, body["message"].clone(), waited(body))),
        "tell" => json!({ "result": hub.tell_here(device, &body["message"]) }),
        "answer" => {
            browser::reply(hub, device, text(body, "text"));
            json!({ "result": true })
        }
        "pair" => told(hub.pair_here(text(body, "session"), waited(body)).map(|info| json!(info))),
        other => json!({ "error": format!("a server does not know how to {other} a browser") }),
    }
}

async fn browser_of(State(ctx): State<Ctx>, Json(body): Json<Value>) -> ApiResult<Response> {
    Ok(reply(crate::sessions::blocking(move || Ok(browsed(&ctx, &body))).await?))
}

pub fn routes() -> Router<Ctx> {
    Router::new()
        .route(VIEW, post(view))
        .route(FLOW, post(flow))
        .route(BROWSER, post(browser_of))
        .layer(DefaultBodyLimit::max(MOST_BYTES))
}
