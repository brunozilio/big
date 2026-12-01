use axum::body::Body;
use axum::http::header::{AUTHORIZATION, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use domain::principal::Principal;
use futures_util::StreamExt;

use super::settings;
use crate::error::{ApiError, ApiResult};
use crate::state::Shared;

const USED_EVERY: i64 = 60;
const CHECKED_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

pub fn cookie_name() -> String {
    format!("{}_session", brand::COMMAND.replace('-', "_"))
}

pub fn random_text(bytes: usize) -> ApiResult<String> {
    Ok(URL_SAFE_NO_PAD.encode(platform::crypto::random(bytes).map_err(ApiError::failed)?))
}

pub fn hashed(secret: &str) -> String {
    platform::crypto::hex(&platform::crypto::sha256(secret.as_bytes()))
}

pub fn token_in(headers: &HeaderMap) -> Option<String> {
    let name = cookie_name();
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
        .filter(|value| !value.is_empty())
}

pub fn bearer_in(headers: &HeaderMap) -> Option<String> {
    let sent = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let token = sent.strip_prefix("Bearer ")?.trim();
    (!token.is_empty()).then(|| token.to_owned())
}

fn secure(shared: &Shared) -> bool {
    settings::public_origin(shared.port).starts_with("https://")
}

pub fn cookie(shared: &Shared, token: &str, seconds: i64) -> String {
    let secure = if secure(shared) { "; Secure" } else { "" };
    format!("{}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={seconds}{secure}", cookie_name())
}

pub fn signed_in(shared: &Shared, person: &Principal) -> ApiResult<HeaderMap> {
    let token = random_text(32)?;
    let now = settings::now();
    let seconds = settings::session_seconds();
    shared.backend.store.forget_expired(now)?;
    shared.backend.store.open_session(&hashed(&token), &person.user, now, now + seconds)?;
    tracing::info!(target: "audit", user = %person.user, "auth.signed_in");
    let mut headers = HeaderMap::new();
    let value = HeaderValue::from_str(&cookie(shared, &token, seconds)).map_err(ApiError::failed)?;
    headers.insert(SET_COOKIE, value);
    Ok(headers)
}

pub fn signed_out(shared: &Shared, headers: &HeaderMap) -> ApiResult<HeaderMap> {
    if let Some(token) = bearer_in(headers) {
        shared.backend.store.close_device_token(&hashed(&token))?;
    } else if let Some(token) = token_in(headers) {
        shared.backend.store.close_session(&hashed(&token))?;
    }
    let mut out = HeaderMap::new();
    out.insert(SET_COOKIE, HeaderValue::from_str(&cookie(shared, "", 0)).map_err(ApiError::failed)?);
    Ok(out)
}

pub fn person(shared: &Shared, headers: &HeaderMap) -> ApiResult<Option<Principal>> {
    if let Some(person) = shared.backend.peers.person(headers) {
        return Ok(Some(person));
    }
    match settings::mode() {
        settings::Mode::Local => Ok(Some(Principal::local(brand::auth::LOCAL_EMAIL.trim()))),
        settings::Mode::Shared => match bearer_in(headers) {
            Some(token) => of_device(shared, &token),
            None => of_page(shared, headers),
        },
    }
}

fn of_page(shared: &Shared, headers: &HeaderMap) -> ApiResult<Option<Principal>> {
    let Some(token) = token_in(headers) else { return Ok(None) };
    Ok(shared.backend.store.session_user(&hashed(&token), settings::now())?)
}

fn of_device(shared: &Shared, token: &str) -> ApiResult<Option<Principal>> {
    let now = settings::now();
    let Some(found) = shared.backend.store.device_user(&hashed(token), now)? else { return Ok(None) };
    if now - found.used >= USED_EVERY {
        shared.backend.store.touch_device(&found.id, now)?;
    }
    Ok(Some(found.person))
}

pub fn lasting(shared: &crate::state::Ctx, headers: &HeaderMap, response: Response) -> Response {
    if settings::mode() != settings::Mode::Shared || shared.backend.peers.verified(headers) {
        return response;
    }
    let (parts, body) = response.into_parts();
    let ended = signed_out_later(std::sync::Arc::clone(shared), headers.clone());
    Response::from_parts(parts, Body::from_stream(body.into_data_stream().take_until(Box::pin(ended))))
}

async fn signed_out_later(shared: crate::state::Ctx, headers: HeaderMap) {
    loop {
        tokio::time::sleep(CHECKED_EVERY).await;
        let (shared, headers) = (std::sync::Arc::clone(&shared), headers.clone());
        let still = tokio::task::spawn_blocking(move || person(&shared, &headers)).await;
        if matches!(still, Ok(Ok(None))) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_cookie_is_found_among_others() {
        let mut headers = HeaderMap::new();
        let line = format!("a=1; {}=tok; b=2", cookie_name());
        headers.insert(COOKIE, HeaderValue::from_str(&line).unwrap_or(HeaderValue::from_static("")));
        assert_eq!(token_in(&headers), Some("tok".to_owned()));
        assert_eq!(token_in(&HeaderMap::new()), None);
    }
}
