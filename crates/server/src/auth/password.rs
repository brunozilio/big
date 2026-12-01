use std::sync::OnceLock;

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use domain::principal::{Principal, UserId, normalized_login};
use serde::Deserialize;
use store::Store;

use super::email::closed;
use super::session;
use super::settings::{self, Method};
use crate::error::{ApiError, ApiResult, done, json as reply, said};
use crate::state::Ctx;

pub const SHORTEST: usize = 8;

#[derive(Debug, Deserialize)]
pub struct Entered {
    login: String,
    password: String,
}

#[derive(Debug, Deserialize)]
pub struct Changed {
    #[serde(default)]
    current: String,
    password: String,
}

#[derive(Debug, Deserialize)]
pub struct Reset {
    password: String,
}

fn refused() -> ApiError {
    ApiError::bad(said("Wrong user or password.", "Usuario o contraseña incorrectos.", "Usuário ou senha incorretos."))
}

fn wrong_current() -> ApiError {
    ApiError::bad(said(
        "The current password is wrong.",
        "La contraseña actual es incorrecta.",
        "A senha atual está errada.",
    ))
}

fn locked() -> ApiError {
    ApiError::bad(said(
        "Too many wrong tries. Wait a few minutes and try again.",
        "Demasiados intentos fallidos. Espera unos minutos y vuelve a intentarlo.",
        "Tentativas erradas demais. Espere alguns minutos e tente de novo.",
    ))
}

fn too_short() -> ApiError {
    ApiError::bad(said(
        format!("The password needs at least {SHORTEST} characters."),
        format!("La contraseña necesita al menos {SHORTEST} caracteres."),
        format!("A senha precisa de pelo menos {SHORTEST} caracteres."),
    ))
}

pub(crate) fn bad_login() -> ApiError {
    ApiError::bad(said(
        "Use up to 64 letters, digits, dots, dashes, underscores or @ in the user name.",
        "Usa hasta 64 letras, dígitos, puntos, guiones, guiones bajos o @ en el usuario.",
        "Use até 64 letras, dígitos, pontos, hífens, sublinhados ou @ no usuário.",
    ))
}

pub(crate) fn taken() -> ApiError {
    ApiError::bad(said("That user name is taken.", "Ese usuario ya existe.", "Esse usuário já existe."))
}

pub(crate) fn missing() -> ApiError {
    ApiError::missing(said("This person does not exist.", "Esta persona no existe.", "Essa pessoa não existe."))
}

fn shut_out(store: &Store, person: &Principal) -> ApiResult<bool> {
    if settings::external_password() || crate::scope::listed_admin(store, &person.email) {
        return Ok(false);
    }
    Ok(store.is_external(&person.user)?)
}

fn local_only(store: &Store, user: &UserId) -> ApiResult<()> {
    if !store.is_external(user)? {
        return Ok(());
    }
    Err(ApiError::bad(said(
        "This person signs in through the external directory and has no password here.",
        "Esta persona entra por el directorio externo y no tiene contraseña aquí.",
        "Essa pessoa entra pelo diretório externo e não tem senha aqui.",
    )))
}

pub(crate) fn hashed(password: &str) -> ApiResult<String> {
    if password.chars().count() < SHORTEST {
        return Err(too_short());
    }
    platform::password::hash(password).map_err(ApiError::failed)
}

fn decoy() -> &'static str {
    static DECOY: OnceLock<String> = OnceLock::new();
    DECOY.get_or_init(|| platform::password::hash("decoy password").unwrap_or_default())
}

async fn matches(stored: Option<String>, password: String) -> bool {
    let compared = tokio::task::spawn_blocking(move || {
        let found = stored.is_some();
        let checked = platform::password::matches(stored.as_deref().unwrap_or_else(|| decoy()), &password);
        found && checked
    });
    compared.await.unwrap_or(false)
}

pub async fn sign_in(State(ctx): State<Ctx>, Json(entered): Json<Entered>) -> ApiResult<Response> {
    if !settings::offers(Method::Password) {
        return Err(closed());
    }
    let login = normalized_login(&entered.login).ok_or_else(refused)?;
    let store = &ctx.backend.store;
    let now = settings::now();
    if !store.try_login(&login, now, settings::login_attempts(), settings::lock_seconds())? {
        tracing::warn!(target: "audit", outcome = "failure", failure.stage = domain::audit::FailureStage::Throttling.word(), "auth.login_locked");
        return Err(locked());
    }
    let person = store.user_by_email(&login)?;
    let stored = match &person {
        Some(person) => store.password_of(&person.user)?,
        None => None,
    };
    let Some(person) = person else {
        let _ = matches(None, entered.password).await;
        return Err(refused());
    };
    let matched = matches(stored, entered.password).await;
    if !matched || shut_out(store, &person)? {
        tracing::warn!(target: "audit", user = %person.user, outcome = "failure", failure.stage = domain::audit::FailureStage::Authentication.word(), "auth.password_refused");
        return Err(refused());
    }
    store.login_succeeded(&login)?;
    let person = store.ensure_user(&person, now)?;
    let headers = session::signed_in(&ctx, &person)?;
    Ok((headers, reply(&person)).into_response())
}

pub async fn change(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(changed): Json<Changed>,
) -> ApiResult<Response> {
    let store = &ctx.backend.store;
    local_only(store, &person.user)?;
    let stored = store.password_of(&person.user)?;
    if stored.is_some() && !matches(stored, changed.current).await {
        return Err(wrong_current());
    }
    store.set_password(&person.user, &hashed(&changed.password)?, settings::now())?;
    tracing::info!(target: "audit", user = %person.user, "auth.password_changed");
    Ok(done())
}

pub async fn reset_password(
    State(ctx): State<Ctx>,
    Path(id): Path<String>,
    Json(reset): Json<Reset>,
) -> ApiResult<Response> {
    let user = UserId(id);
    let store = &ctx.backend.store;
    store.user(&user)?.ok_or_else(missing)?;
    local_only(store, &user)?;
    store.set_password(&user, &hashed(&reset.password)?, settings::now())?;
    store.close_sessions_of(&user)?;
    tracing::info!(target: "audit", user = %user, "auth.password_reset_by_admin");
    Ok(done())
}

pub fn setup_token() -> Option<String> {
    let file = settings::setup_file();
    if file.is_empty() || settings::mode() != settings::Mode::Shared {
        return None;
    }
    std::fs::read_to_string(file).ok().map(|text| text.trim().to_owned()).filter(|token| token.len() >= 16)
}

pub fn unclaimed(store: &Store) -> ApiResult<bool> {
    Ok(!store.any_has_password(&crate::scope::admins(store)?)?)
}

pub fn setup_open(store: &Store) -> ApiResult<bool> {
    Ok(setup_token().is_some() && unclaimed(store)?)
}

fn same(given: &str, wanted: &str) -> bool {
    let given = platform::crypto::sha256(given.as_bytes());
    let wanted = platform::crypto::sha256(wanted.as_bytes());
    given.iter().zip(wanted.iter()).fold(0u8, |diff, (a, b)| diff | (a ^ b)) == 0
}

fn setup_closed() -> ApiError {
    ApiError::bad(said(
        "This server is already set up.",
        "Este servidor ya está configurado.",
        "Este servidor já está configurado.",
    ))
}

fn not_admin() -> ApiError {
    ApiError::bad(said(
        "Use the admin user chosen in the installation.",
        "Usa el usuario administrador elegido en la instalación.",
        "Use o usuário admin escolhido na instalação.",
    ))
}

#[derive(Debug, Deserialize)]
pub struct Claimed {
    token: String,
    login: String,
    password: String,
}

pub async fn set_up(State(ctx): State<Ctx>, Json(claimed): Json<Claimed>) -> ApiResult<Response> {
    let store = &ctx.backend.store;
    let Some(token) = setup_token().filter(|_| settings::offers(Method::Password)) else { return Err(setup_closed()) };
    if !unclaimed(store)? {
        return Err(setup_closed());
    }
    if !same(claimed.token.trim(), &token) {
        tracing::warn!(target: "audit", outcome = "failure", failure.stage = domain::audit::FailureStage::Authorization.word(), "auth.setup_refused");
        return Err(ApiError::bad(said(
            "The setup link is wrong.",
            "El enlace de configuración es incorrecto.",
            "O link de configuração está errado.",
        )));
    }
    let login = normalized_login(&claimed.login).ok_or_else(bad_login)?;
    let configured = crate::scope::configured_admins();
    if !configured.is_empty() && !configured.contains(&login) {
        return Err(not_admin());
    }
    let hash = hashed(&claimed.password)?;
    let now = settings::now();
    let wanted =
        Principal { user: UserId(format!("u-{}", uuid::Uuid::new_v4().simple())), email: login, name: String::new() };
    let person = crate::scope::claim_admin(store, &wanted, &hash, now)?.ok_or_else(setup_closed)?;
    tracing::info!(target: "audit", user = %person.user, "auth.setup_admin");
    let headers = session::signed_in(&ctx, &person)?;
    Ok((headers, reply(&person)).into_response())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn person(login: &str) -> Principal {
        Principal { user: UserId(format!("u-{login}")), email: login.to_owned(), name: String::new() }
    }

    fn the_setup_closes_everywhere(servers: &[Arc<Store>; 2]) {
        let [a, b] = servers;
        assert!(unclaimed(a).expect("a") && unclaimed(b).expect("b"));
        let first = crate::scope::claim_admin(a, &person("ana"), "h", 1).expect("asked");
        assert_eq!(first.map(|first| first.email), Some("ana".to_owned()));
        assert!(!unclaimed(a).expect("a") && !unclaimed(b).expect("b"), "closed on both at once");
        assert!(crate::scope::listed_admin(b, "ana"));
        assert_eq!(crate::scope::claim_admin(b, &person("bia"), "h", 2).expect("asked"), None);
        assert!(crate::scope::listed_admin(a, "ana") && !crate::scope::listed_admin(a, "bia"));
    }

    #[test]
    fn the_setup_claimed_on_one_server_is_closed_on_the_other() {
        let place = crate::two_servers::sqlite();
        the_setup_closes_everywhere(&place.servers);
    }

    #[test]
    #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
    fn the_setup_claimed_on_one_server_is_closed_on_the_other_on_postgres() {
        let Some(place) = crate::two_servers::postgres() else { return };
        the_setup_closes_everywhere(&place.servers);
    }
}
