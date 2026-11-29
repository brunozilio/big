use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::Extension;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use domain::principal::Principal;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use store::RelayDevice;

use crate::auth::session::{hashed, random_text};
use crate::auth::settings;
use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::{Ctx, held};

pub const STATUS: &str = "/api/relay";
pub const PAIRING: &str = "/api/relay/pairing";
pub const CLAIM: &str = "/api/relay/claim";
pub const STREAM: &str = "/api/relay/stream";
pub const REPLY: &str = "/api/relay/reply";
pub const LOOPBACK: &str = "/api/relay/loopback";
pub const DEVICE: &str = "/api/relay/devices/{device}";

const CODE_LASTS: Duration = Duration::from_secs(300);
const TOKEN_BYTES: usize = 32;
const CODE_BYTES: usize = 24;
const LONGEST: usize = 100;

static CODES: Mutex<Vec<(String, String, Instant)>> = Mutex::new(Vec::new());

pub const OWNER_PREFIX: &str = "owner:";

pub fn of_owner(owner: &str) -> String {
    format!("{OWNER_PREFIX}{owner}")
}

pub fn open_path(path: &str) -> bool {
    path == CLAIM || path == STREAM || path == REPLY || path == LOOPBACK
}

fn issue(owner: &str) -> ApiResult<String> {
    let code = random_text(CODE_BYTES)?;
    let mut codes = held(&CODES);
    codes.retain(|(_, _, born)| born.elapsed() < CODE_LASTS);
    codes.push((hashed(&code), owner.to_owned(), Instant::now()));
    Ok(code)
}

fn redeem(code: &str) -> Option<String> {
    let wanted = hashed(code);
    let mut codes = held(&CODES);
    codes.retain(|(_, _, born)| born.elapsed() < CODE_LASTS);
    let found = codes.iter().position(|(kept, _, _)| *kept == wanted)?;
    Some(codes.remove(found).1)
}

fn refused() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "device_unpaired",
        said(
            "This device is not paired. Pair it again from the app.",
            "Este dispositivo no está vinculado. Vincúlalo de nuevo desde la app.",
            "Este dispositivo não está pareado. Pareie de novo pelo app.",
        ),
    )
}

fn paired(ctx: &Ctx, headers: &HeaderMap) -> ApiResult<RelayDevice> {
    let token = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(refused)?;
    ctx.backend.store.relay_device(&hashed(token))?.ok_or_else(refused)
}

pub async fn pairing(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let code = issue(person.owner())?;
    Ok(reply(json!({ "code": code, "server": settings::public_base(ctx.port) })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Claim {
    code: String,
    device_id: String,
    kind: String,
    #[serde(default)]
    name: String,
}

fn plain(text: &str) -> bool {
    !text.is_empty() && text.len() <= LONGEST
}

pub async fn claim(State(ctx): State<Ctx>, Json(claim): Json<Claim>) -> ApiResult<Response> {
    let (device, kind) = (claim.device_id.trim(), claim.kind.trim());
    if !plain(device) || !plain(kind) {
        return Err(ApiError::bad(said(
            "Send the deviceId and the kind.",
            "Envía el deviceId y el kind.",
            "Informe o deviceId e o kind.",
        )));
    }
    let owner = redeem(claim.code.trim()).ok_or_else(|| {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "pairing_expired",
            said(
                "This pairing code expired. Pair again in the app.",
                "Este código de vinculación venció. Vincula de nuevo en la app.",
                "Este código de pareamento venceu. Pareie de novo no app.",
            ),
        )
    })?;
    let token = random_text(TOKEN_BYTES)?;
    let name: String = claim.name.trim().chars().take(80).collect();
    let name = if name.is_empty() { kind.to_owned() } else { name };
    let kept = RelayDevice { device: device.to_owned(), owner, kind: kind.to_owned(), name, created: settings::now() };
    ctx.backend.store.add_relay_device(&hashed(&token), &kept)?;
    tracing::info!(device = %kept.device, kind = %kept.kind, "a device was paired");
    Ok(reply(json!({ "token": token, "server": settings::public_base(ctx.port) })))
}

pub async fn stream(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Query(sent): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let device = paired(&ctx, &headers)?;
    let info = device_relay::hello(&device.device, &device.kind, &json!(sent), &device.name).ok_or_else(refused)?;
    let told = device_relay::open(&ctx.backend.devices, info, Some(device.owner))
        .map(|text| Ok::<Event, Infallible>(Event::default().data(text)));
    Ok(Sse::new(told).into_response())
}

pub async fn answer(State(ctx): State<Ctx>, headers: HeaderMap, body: String) -> ApiResult<Response> {
    let device = paired(&ctx, &headers)?;
    device_relay::reply(&ctx.backend.devices, &device.device, &body);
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

fn devices_of(ctx: &Ctx, owner: &str) -> ApiResult<Value> {
    let connected = ctx.backend.devices.owned_by(owner);
    let kept = ctx.backend.store.relay_devices_of(owner)?;
    let listed: Vec<Value> = kept
        .iter()
        .map(|device| {
            let live = connected.iter().find(|info| info.device_id == device.device);
            json!({
                "device": device.device,
                "kind": device.kind,
                "name": live.map_or(device.name.as_str(), |info| info.name.as_str()),
                "platform": live.map(|info| info.platform.clone()).unwrap_or_default(),
                "created": device.created,
                "connected": live.is_some(),
            })
        })
        .collect();
    Ok(json!(listed))
}

pub async fn status(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Json<Value>> {
    let kinds: Vec<Value> = app::declared_devices().iter().map(|device| json!({ "kind": device.kind })).collect();
    Ok(Json(json!({
        "cloud": crate::scope::shared_mode(),
        "server": settings::public_base(ctx.port),
        "kinds": kinds,
        "devices": devices_of(&ctx, person.owner())?,
    })))
}

pub async fn forget(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(device): Path<String>,
) -> ApiResult<Response> {
    let owner = person.owner();
    if !ctx.backend.store.forget_relay_device(owner, &device)? {
        return Err(ApiError::missing(said(
            "There is no such device.",
            "No existe ese dispositivo.",
            "Não existe esse dispositivo.",
        )));
    }
    ctx.backend.devices.unlink_device(owner, &device);
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub fn scope(ctx: &Ctx) {
    if !crate::scope::shared_mode() {
        return;
    }
    let weak = std::sync::Arc::downgrade(ctx);
    ctx.backend.devices.scoped(std::sync::Arc::new(move |key: &str| {
        if let Some(owner) = key.strip_prefix(OWNER_PREFIX) {
            return Some(owner.to_owned());
        }
        let shared = weak.upgrade()?;
        match key.strip_prefix(crate::relay_service::CONNECTOR_PREFIX) {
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
        let code = issue("ana").unwrap_or_default();
        assert_eq!(redeem("wrong"), None);
        assert_eq!(redeem(&code), Some("ana".to_owned()));
        assert_eq!(redeem(&code), None);
    }

    #[test]
    fn only_the_device_routes_that_carry_their_own_proof_are_open() {
        assert!(open_path(CLAIM) && open_path(STREAM) && open_path(REPLY) && open_path(LOOPBACK));
        assert!(!open_path(PAIRING) && !open_path(STATUS) && !open_path("/api/relay/devices/d-1"));
    }
}
