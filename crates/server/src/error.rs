use axum::Json;
use axum::extract::{Request, State};
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use domain::Language;
use serde::Serialize;
use serde_json::json;

use crate::state::Ctx;

const RETRY_SECONDS: HeaderValue = HeaderValue::from_static("2");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spoken {
    english: String,
    spanish: String,
    portuguese: String,
}

impl Spoken {
    pub fn in_language(&self, language: Language) -> String {
        language.pick(&self.english, &self.spanish, &self.portuguese).clone()
    }
}

pub fn said(english: impl Into<String>, spanish: impl Into<String>, portuguese: impl Into<String>) -> Spoken {
    Spoken { english: english.into(), spanish: spanish.into(), portuguese: portuguese.into() }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    message: String,
    spoken: Option<Spoken>,
}

impl From<&str> for Told {
    fn from(message: &str) -> Told {
        Told { message: message.to_owned(), spoken: None }
    }
}

impl From<String> for Told {
    fn from(message: String) -> Told {
        Told { message, spoken: None }
    }
}

impl From<Spoken> for Told {
    fn from(spoken: Spoken) -> Told {
        Told { message: spoken.portuguese.clone(), spoken: Some(spoken) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub spoken: Option<Spoken>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<Told>) -> ApiError {
        let told = message.into();
        ApiError { status, code, message: told.message, spoken: told.spoken }
    }

    pub fn bad(message: impl Into<Told>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, "validation", message)
    }

    pub fn missing(message: impl Into<Told>) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn busy(message: impl Into<Told>) -> ApiError {
        ApiError::new(StatusCode::CONFLICT, "busy", message)
    }

    pub fn told(&self, language: Language) -> String {
        self.spoken.as_ref().map_or_else(|| self.message.clone(), |spoken| spoken.in_language(language))
    }

    fn answer(&self, message: &str) -> Response {
        let mut response =
            (self.status, Json(json!({ "error": { "code": self.code, "message": message } }))).into_response();
        if self.status == StatusCode::SERVICE_UNAVAILABLE {
            response.headers_mut().insert(RETRY_AFTER, RETRY_SECONDS);
        }
        response
    }

    pub fn failed(message: impl ToString) -> ApiError {
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "failed", message.to_string())
    }

    pub fn upstream(message: impl ToString) -> ApiError {
        ApiError::new(StatusCode::BAD_GATEWAY, "upstream", message.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = self.answer(&self.message);
        if self.spoken.is_some() {
            response.extensions_mut().insert(self);
        }
        response
    }
}

pub fn most_body() -> usize {
    brand::server::BODY_MOST_MB.count(1..=4095, 32) << 20
}

pub fn body_too_large() -> ApiError {
    let most = most_body() >> 20;
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
        said(
            format!("What was sent is over {most} MB, counting the data that goes with the file."),
            format!("Lo enviado supera los {most} MB, contando los datos que van con el archivo."),
            format!("O envio passa de {most} MB, contando os dados que vão junto com o arquivo."),
        ),
    )
}

pub async fn localized(State(ctx): State<Ctx>, request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let plain = response.status() == StatusCode::PAYLOAD_TOO_LARGE;
    let told = response.extensions_mut().remove::<ApiError>();
    match told.or_else(|| plain.then(body_too_large)) {
        Some(error) => error.answer(&error.told(ctx.backend.store.language().unwrap_or_default())),
        None => response,
    }
}

fn late(kept: bool) -> ApiError {
    let told = if kept {
        said(
            "This question stopped waiting before your answer. The answer is kept in case the same question comes back.",
            "Esta pregunta dejó de esperar antes de tu respuesta. La respuesta queda guardada por si vuelve la misma pregunta.",
            "Essa pergunta parou de esperar antes da sua resposta. A resposta fica guardada, para o caso de a mesma pergunta voltar.",
        )
    } else {
        said(
            "This question no longer waits for an answer, so yours was not used.",
            "Esta pregunta ya no espera respuesta, así que la tuya no se usó.",
            "Essa pergunta não espera mais resposta; a sua não foi usada.",
        )
    };
    ApiError::new(StatusCode::CONFLICT, "late", told)
}

impl From<orchestrator::Error> for ApiError {
    fn from(error: orchestrator::Error) -> ApiError {
        let text = error.to_string();
        match error {
            orchestrator::Error::Late { kept, .. } => late(kept),
            orchestrator::Error::NotWaiting { .. } => ApiError::busy(said(
                "Nothing waits for an answer here anymore.",
                "Ya nada espera una respuesta aquí.",
                "Nada mais espera resposta aqui.",
            )),
            orchestrator::Error::Ended(_)
            | orchestrator::Error::Contended(_)
            | orchestrator::Error::Content(_) => ApiError::busy(text),
            orchestrator::Error::UnknownStep(_)
            | orchestrator::Error::UnknownAsk(_)
            | orchestrator::Error::UnknownItem(_)
            | orchestrator::Error::UnknownLeaseToken => ApiError::missing(text),
            orchestrator::Error::Lease(_) => ApiError::upstream(text),
            orchestrator::Error::Branch(_) => ApiError::bad(text),
            orchestrator::Error::Store(_) | orchestrator::Error::Script(_) => ApiError::failed(text),
        }
    }
}

impl From<store::Error> for ApiError {
    fn from(error: store::Error) -> ApiError {
        ApiError::failed(error)
    }
}

impl From<connectors::ActionError> for ApiError {
    fn from(error: connectors::ActionError) -> ApiError {
        let code = if error.needs_reconnect() { "reconnect" } else { "upstream" };
        ApiError::new(StatusCode::BAD_GATEWAY, code, error.shown().to_string())
    }
}

pub fn json(value: impl Serialize) -> Response {
    Json(value).into_response()
}

pub fn done() -> Response {
    StatusCode::NO_CONTENT.into_response()
}
