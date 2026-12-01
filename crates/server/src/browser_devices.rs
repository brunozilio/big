use std::collections::HashMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::Extension;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::header::{AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use domain::principal::Principal;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use store::{BrowserDevice, ServerRow, Store};

use crate::auth::session::{hashed, random_text};
use crate::auth::settings;
use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::Ctx;

pub const PAIRING: &str = "/api/browser/pairing";
pub const CLAIM: &str = "/api/browser/claim";
pub const STREAM: &str = "/api/browser/stream";
pub const REPLY: &str = "/api/browser/reply";
pub const LOOPBACK: &str = "/api/browser/loopback";
pub const PACKAGE: &str = "/api/browser/extension.zip";
pub const DEVICES: &str = "/api/browser/devices";
pub const DEVICE: &str = "/api/browser/devices/{device}";

const CODE_LASTS_MS: i64 = 300_000;
const PAIRED_BY: &str = "browser-pairing";
const ANSWERED_WITHIN: Duration = Duration::from_secs(30);
const CHECKED_EVERY: Duration = Duration::from_secs(10);
const TOKEN_BYTES: usize = 32;
const CODE_BYTES: usize = 24;

static PACKAGED: std::sync::OnceLock<Result<browser::Packaged, String>> = std::sync::OnceLock::new();

pub fn packaged() -> Result<&'static browser::Packaged, String> {
    PACKAGED.get_or_init(browser::packaged).as_ref().map_err(Clone::clone)
}

pub fn build() -> Option<&'static str> {
    packaged().ok().map(|made| made.build.as_str())
}

pub const OWNER_PREFIX: &str = "owner:";

pub fn of_owner(owner: &str) -> String {
    format!("{OWNER_PREFIX}{owner}")
}

pub fn open_path(path: &str) -> bool {
    path == CLAIM || path == STREAM || path == REPLY || path == LOOPBACK || path == browser::LOGIC_ROUTE
}

pub const SIGNATURE_HEADER: &str = "x-logic-signature";
pub const KEY_HEADER: &str = "x-logic-key";

pub async fn logic() -> Response {
    let served = browser::logic();
    let mut response = (
        [
            (CONTENT_TYPE, "text/javascript; charset=utf-8".to_owned()),
            (axum::http::header::CACHE_CONTROL, "no-store".to_owned()),
            (axum::http::header::ACCESS_CONTROL_EXPOSE_HEADERS, format!("{SIGNATURE_HEADER}, {KEY_HEADER}")),
        ],
        served.code.clone(),
    )
        .into_response();
    if let Some(signed) = crate::browser_logic::signed() {
        for (name, value) in [(SIGNATURE_HEADER, &signed.signature), (KEY_HEADER, &signed.key)] {
            if let Ok(value) = axum::http::HeaderValue::from_str(value) {
                response.headers_mut().insert(name, value);
            }
        }
    }
    response
}

fn issue(store: &Store, owner: &str) -> ApiResult<String> {
    let code = random_text(CODE_BYTES)?;
    let row = ServerRow { id: hashed(&code), holder: String::new(), body: owner.to_owned() };
    store.put_server_row(PAIRED_BY, &row, CODE_LASTS_MS)?;
    Ok(code)
}

fn redeem(store: &Store, code: &str) -> ApiResult<Option<String>> {
    Ok(store.take_server_row(PAIRED_BY, &hashed(code))?)
}

fn refused() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "browser_unpaired",
        said(
            "This browser is not paired. Connect it again from the app.",
            "Este navegador no está vinculado. Conéctalo de nuevo desde la app.",
            "Este navegador não está pareado. Conecte de novo pelo app.",
        ),
    )
}

fn paired(ctx: &Ctx, headers: &HeaderMap) -> ApiResult<BrowserDevice> {
    let token = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(refused)?;
    ctx.backend.store.browser_device(&hashed(token))?.ok_or_else(refused)
}

pub async fn pairing(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let code = issue(&ctx.backend.store, person.owner())?;
    Ok(reply(json!({ "code": code, "server": settings::public_base(ctx.port) })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Claim {
    code: String,
    device_id: String,
    #[serde(default)]
    name: String,
}

pub async fn claim(State(ctx): State<Ctx>, Json(claim): Json<Claim>) -> ApiResult<Response> {
    let device = claim.device_id.trim();
    if device.is_empty() || device.len() > 100 {
        return Err(ApiError::bad(said("Send the deviceId.", "Envía el deviceId.", "Informe o deviceId.")));
    }
    let owner = redeem(&ctx.backend.store, claim.code.trim())?.ok_or_else(|| {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "pairing_expired",
            said(
                "This pairing code expired. Click Connect in the app again.",
                "Este código de vinculación venció. Haz clic en Conectar en la app de nuevo.",
                "Este código de pareamento venceu. Clique em Conectar no app de novo.",
            ),
        )
    })?;
    let token = random_text(TOKEN_BYTES)?;
    let name: String = claim.name.trim().chars().take(80).collect();
    let name = if name.is_empty() { "Chrome".to_owned() } else { name };
    let kept = BrowserDevice { device: device.to_owned(), owner, name, created: settings::now() };
    ctx.backend.store.add_browser_device(&hashed(&token), &kept)?;
    tracing::info!(device = %kept.device, "a browser was paired");
    let key = crate::browser_logic::signed().map(|signed| signed.key.clone());
    Ok(reply(json!({ "token": token, "server": settings::public_base(ctx.port), "logicKey": key })))
}

pub async fn stream(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Query(sent): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let device = paired(&ctx, &headers)?;
    let forgotten = Box::pin(forgotten_later(std::sync::Arc::clone(&ctx), headers.clone()));
    let mut hello = json!(sent);
    hello["deviceId"] = json!(device.device);
    if hello["name"].as_str().is_none_or(str::is_empty) {
        hello["name"] = json!(device.name);
    }
    let (info, build) = browser::hello(&hello).ok_or_else(refused)?;
    let told = browser::open(&ctx.backend.browser, info, &build, Some(device.owner))
        .map(|text| Ok::<Event, Infallible>(Event::default().data(text)))
        .take_until(forgotten);
    Ok(ctx.drain.ending(Sse::new(told).into_response()))
}

async fn forgotten_later(ctx: Ctx, headers: HeaderMap) {
    loop {
        tokio::time::sleep(CHECKED_EVERY).await;
        let (ctx, headers) = (std::sync::Arc::clone(&ctx), headers.clone());
        let still = tokio::task::spawn_blocking(move || paired(&ctx, &headers).map_err(|error| error.status)).await;
        if matches!(still, Ok(Err(StatusCode::UNAUTHORIZED))) {
            return;
        }
    }
}

pub async fn answer(State(ctx): State<Ctx>, headers: HeaderMap, body: String) -> ApiResult<Response> {
    let device = paired(&ctx, &headers)?;
    if !ctx.backend.browser.linked_here(&device.device)
        && let Some((together, server)) = crate::browser_links::linked_to(&ctx, &device.device)
    {
        let asked = json!({ "do": "answer", "device": device.device, "text": body });
        together.call(&server, crate::peers::BROWSER, &asked, ANSWERED_WITHIN).await?;
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    browser::reply(&ctx.backend.browser, &device.device, &body);
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn loopback(State(ctx): State<Ctx>, headers: HeaderMap, body: String) -> ApiResult<Response> {
    let device = paired(&ctx, &headers)?;
    let sent: Value = serde_json::from_str(&body).unwrap_or_default();
    let flow = sent["flow"].as_str().unwrap_or_default();
    let origin = sent["origin"].as_str().unwrap_or_default();
    let (status, body, done) = crate::sign_in::relayed(&ctx, flow, &device.owner, origin, &sent["request"]).await;
    Ok(reply(json!({ "status": status, "body": body, "done": done })))
}

pub async fn package() -> ApiResult<Response> {
    let made = packaged().map_err(ApiError::failed)?;
    let disposition = format!("attachment; filename=\"{}\"", made.name);
    Ok(([(CONTENT_TYPE, "application/zip".to_owned()), (CONTENT_DISPOSITION, disposition)], made.bytes.clone())
        .into_response())
}

pub fn devices_of(ctx: &Ctx, owner: &str) -> ApiResult<Value> {
    let connected = ctx.backend.browser.owned_by(owner);
    let kept = ctx.backend.store.browser_devices_of(owner)?;
    let listed: Vec<Value> = kept
        .iter()
        .map(|device| {
            let live = connected.iter().find(|browser| browser.device_id == device.device);
            json!({
                "device": device.device,
                "name": live.map_or(device.name.as_str(), |browser| browser.name.as_str()),
                "created": device.created,
                "connected": live.is_some(),
            })
        })
        .collect();
    Ok(json!(listed))
}

pub async fn devices(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    Ok(reply(devices_of(&ctx, person.owner())?))
}

pub async fn forget(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(device): Path<String>,
) -> ApiResult<Response> {
    let owner = person.owner();
    if !ctx.backend.store.forget_browser_device(owner, &device)? {
        return Err(ApiError::missing(said(
            "There is no such browser.",
            "No existe ese navegador.",
            "Não existe esse navegador.",
        )));
    }
    ctx.backend.browser.unlink_device(owner, &device);
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub fn scope(ctx: &Ctx) {
    if !crate::scope::shared_mode() {
        return;
    }
    let weak = std::sync::Arc::downgrade(ctx);
    ctx.backend.browser.scoped(std::sync::Arc::new(move |key: &str| {
        if let Some(owner) = key.strip_prefix(OWNER_PREFIX) {
            return Some(owner.to_owned());
        }
        let shared = weak.upgrade()?;
        match key.strip_prefix(crate::connector_browser::CONNECTOR_PREFIX) {
            Some(connection) => shared.backend.store.owner_of(store::ownership::CONNECTION, connection).ok(),
            None => crate::scope::session_owner(&shared, key),
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pairing_code_is_used_once() {
        let store = Store::in_memory(0).expect("store");
        let code = issue(&store, "ana").unwrap_or_default();
        assert_eq!(redeem(&store, "wrong"), Ok(None));
        assert_eq!(redeem(&store, &code), Ok(Some("ana".to_owned())));
        assert_eq!(redeem(&store, &code), Ok(None));
    }

    #[test]
    fn only_the_browser_routes_that_carry_their_own_proof_are_open() {
        assert!(open_path(CLAIM) && open_path(STREAM) && open_path(REPLY) && open_path(LOOPBACK) && open_path(browser::LOGIC_ROUTE));
        assert!(!open_path(PAIRING) && !open_path(DEVICES) && !open_path(PACKAGE));
    }
}
