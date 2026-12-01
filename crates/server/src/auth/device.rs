use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use domain::principal::Principal;
use serde::Deserialize;
use serde_json::json;
use store::{DeviceAsked, DeviceExchange, DeviceOpened};

use super::session::{hashed, random_text};
use super::settings::{self, Mode};
use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::state::Ctx;

pub const TERMINAL: &str = "terminal";
pub const MOBILE: &str = "mobile";
const PAGE: &str = "/terminal";
const PAIR_PAGE: &str = "/connect";
const PAIR_SECONDS: i64 = 120;
const ALPHABET: &[u8; 20] = b"BCDFGHJKLMNPQRSTVWXZ";
const LETTERS: usize = 8;
const SECRET_BYTES: usize = 32;
const TOKEN_BYTES: usize = 32;
const LONGEST_NAME: usize = 80;
const MOST_WAITING: i64 = 500;
const ASK_EVERY: u64 = 3;

#[derive(Debug, Deserialize)]
pub struct Asked {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
pub struct Exchanged {
    code: String,
    #[serde(default)]
    device: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Decided {
    approve: bool,
}

fn named(text: &str) -> Option<String> {
    let name: String = text.chars().filter(|letter| !letter.is_control()).take(LONGEST_NAME).collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn short_code() -> ApiResult<String> {
    let mut code = String::new();
    while code.len() < LETTERS {
        let bytes = platform::crypto::random(LETTERS * 2).map_err(ApiError::failed)?;
        let fair = bytes.into_iter().filter(|byte| *byte < 240);
        let letters = fair.filter_map(|byte| ALPHABET.get(usize::from(byte) % ALPHABET.len()));
        code.extend(letters.take(LETTERS - code.len()).map(|letter| char::from(*letter)));
    }
    Ok(code)
}

fn spelled(code: &str) -> String {
    let (left, right) = code.split_at(LETTERS / 2);
    format!("{left}-{right}")
}

fn plain(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).map(|letter| letter.to_ascii_uppercase()).collect()
}

fn local_only() -> ApiError {
    ApiError::bad(said(
        "This app has no sign-in.",
        "Esta app no tiene inicio de sesión.",
        "Este app não tem login.",
    ))
}

fn unknown() -> ApiError {
    ApiError::new(
        StatusCode::GONE,
        "device_gone",
        said("This code expired.", "Este código venció.", "Este código venceu."),
    )
}

fn denied() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "device_denied",
        said("Access was denied.", "El acceso fue denegado.", "O acesso foi negado."),
    )
}

fn crowded() -> ApiError {
    ApiError::new(
        StatusCode::TOO_MANY_REQUESTS,
        "device_crowded",
        said(
            "Too many sign-in requests are waiting. Try again in a few minutes.",
            "Hay demasiadas solicitudes en espera. Prueba de nuevo en unos minutos.",
            "Há pedidos demais esperando. Tente de novo em alguns minutos.",
        ),
    )
}

fn shared_only() -> ApiResult<()> {
    if settings::mode() == Mode::Shared { Ok(()) } else { Err(local_only()) }
}

pub async fn request(State(ctx): State<Ctx>, Json(asked): Json<Asked>) -> ApiResult<Response> {
    shared_only()?;
    let now = settings::now();
    let store = &ctx.backend.store;
    let (secret, code) = (random_text(SECRET_BYTES)?, short_code()?);
    let lasts = settings::code_seconds();
    let (hidden, short) = (hashed(&secret), hashed(&code));
    let name = named(&asked.name).unwrap_or_else(|| TERMINAL.to_owned());
    let wanted = DeviceAsked {
        secret: &hidden,
        code: Some(&short),
        kind: TERMINAL,
        name: &name,
        approved_by: None,
        created: now,
        expires: now + lasts,
    };
    if !store.ask_device_within(&wanted, MOST_WAITING)? {
        return Err(crowded());
    }
    let code = spelled(&code);
    let page = format!("{}{PAGE}", settings::public_base(ctx.port));
    Ok(reply(json!({
        "device": secret, "code": code, "page": page, "url": format!("{page}#{code}"),
        "expiresIn": lasts, "every": ASK_EVERY,
    })))
}

pub async fn pair(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    shared_only()?;
    let now = settings::now();
    let store = &ctx.backend.store;
    store.forget_device_requests(&person.user, MOBILE)?;
    let secret = random_text(SECRET_BYTES)?;
    let hidden = hashed(&secret);
    let lasts = settings::code_seconds().min(PAIR_SECONDS);
    let wanted = DeviceAsked {
        secret: &hidden,
        code: None,
        kind: MOBILE,
        name: MOBILE,
        approved_by: Some(&person.user),
        created: now,
        expires: now + lasts,
    };
    if !store.ask_device_within(&wanted, MOST_WAITING)? {
        return Err(crowded());
    }
    tracing::info!(target: "audit", user = %person.user, "auth.device_code_issued");
    let base = settings::public_base(ctx.port);
    let secure = base.starts_with("https://");
    Ok(reply(json!({ "url": format!("{base}{PAIR_PAGE}#{secret}"), "expiresIn": lasts, "secure": secure })))
}

pub async fn unpair(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    ctx.backend.store.forget_device_requests(&person.user, MOBILE)?;
    Ok(done())
}

pub async fn exchange(State(ctx): State<Ctx>, Json(sent): Json<Exchanged>) -> ApiResult<Response> {
    shared_only()?;
    let (id, token, now) = (uuid::Uuid::new_v4().simple().to_string(), random_text(TOKEN_BYTES)?, settings::now());
    let name = sent.device.as_deref().and_then(named);
    let opened = DeviceOpened {
        id: &id,
        token: &hashed(&token),
        name: name.as_deref(),
        now,
        expires: now + settings::device_seconds(),
    };
    match ctx.backend.store.open_device(&hashed(sent.code.trim()), &opened)? {
        DeviceExchange::Waiting => Ok((StatusCode::ACCEPTED, Json(json!({ "state": "waiting" }))).into_response()),
        DeviceExchange::Denied => Err(denied()),
        DeviceExchange::Gone => Err(unknown()),
        DeviceExchange::Opened(user) => {
            tracing::info!(target: "audit", %user, device = %id, "auth.device_signed_in");
            Ok(reply(json!({ "token": token, "id": id })))
        }
    }
}

pub async fn asked(State(ctx): State<Ctx>, Path(code): Path<String>) -> ApiResult<Response> {
    let found = ctx.backend.store.device_request(&hashed(&plain(&code)), settings::now())?.ok_or_else(unknown)?;
    Ok(reply(json!(found)))
}

pub async fn decide(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(code): Path<String>,
    Json(decided): Json<Decided>,
) -> ApiResult<Response> {
    shared_only()?;
    let code = hashed(&plain(&code));
    if !ctx.backend.store.decide_device(&code, &person.user, decided.approve, settings::now())? {
        return Err(unknown());
    }
    tracing::info!(target: "audit", user = %person.user, approved = decided.approve, "auth.device_decided");
    Ok(done())
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    Ok(reply(json!(ctx.backend.store.devices_of(&person.user, settings::now())?)))
}

pub async fn revoke(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    if ctx.backend.store.close_device(&person.user, &id)? {
        tracing::info!(target: "audit", user = %person.user, device = %id, "auth.device_revoked");
    }
    Ok(done())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_code_is_spelled_in_two_halves_and_read_back_however_it_is_typed() {
        let code = short_code().unwrap_or_default();
        assert_eq!(code.len(), LETTERS);
        assert!(code.bytes().all(|letter| ALPHABET.contains(&letter)), "{code}");
        let shown = spelled(&code);
        assert_eq!(shown.len(), LETTERS + 1);
        assert_eq!(plain(&shown.to_lowercase()), code);
        assert_eq!(plain(&shown.replace('-', " ")), code);
    }

    #[test]
    fn a_device_name_is_one_line_and_short() {
        assert_eq!(named(" mac\u{1b}[2J\n ").as_deref(), Some("mac[2J"));
        assert_eq!(named(" \n"), None);
        assert_eq!(named(&"a".repeat(500)).map(|name| name.len()), Some(LONGEST_NAME));
    }
}
