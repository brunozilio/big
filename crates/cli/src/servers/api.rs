use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde_json::Value;

const CONNECTS_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct Api {
    pub base: String,
    pub here: bool,
    token: String,
    http: reqwest::Client,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Refused {
    pub status: u16,
    pub unsent: bool,
    pub message: String,
}

impl Refused {
    fn broken(message: impl std::fmt::Display) -> Refused {
        Refused { status: 0, unsent: false, message: message.to_string() }
    }

    fn unreachable(error: reqwest::Error) -> Refused {
        Refused { unsent: error.is_connect(), ..Refused::broken(error.without_url()) }
    }

    pub fn lost(&self) -> bool {
        matches!(self.status, 401 | 404 | 410)
    }
}

impl From<Refused> for String {
    fn from(refused: Refused) -> String {
        refused.message
    }
}

fn told(status: StatusCode, body: &Value) -> String {
    let error = &body["error"];
    let said = error.as_str().or_else(|| error["message"].as_str());
    said.map_or_else(|| format!("the server answered {status}"), str::to_owned)
}

pub async fn answered(response: Response) -> Result<Value, Refused> {
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(body);
    }
    Err(Refused { status: status.as_u16(), unsent: false, message: told(status, &body) })
}

impl Api {
    pub fn at(base: &str, token: &str, here: bool) -> Result<Api, String> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECTS_WITHIN)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Api { base: base.trim_end_matches('/').to_owned(), here, token: token.trim().to_owned(), http })
    }

    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self.http.request(method, format!("{}{path}", self.base));
        if self.token.is_empty() { request } else { request.bearer_auth(&self.token) }
    }

    pub async fn stream(&self, path: &str) -> Result<Response, Refused> {
        let response = self.request(Method::GET, path).send().await.map_err(Refused::unreachable)?;
        if response.status().is_success() {
            return Ok(response);
        }
        Err(answered(response).await.err().unwrap_or_else(|| Refused::broken("the server sent no events")))
    }

    async fn sent(&self, request: RequestBuilder) -> Result<Value, Refused> {
        answered(request.send().await.map_err(Refused::unreachable)?).await
    }

    pub async fn get(&self, path: &str) -> Result<Value, Refused> {
        self.sent(self.request(Method::GET, path)).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, Refused> {
        self.sent(self.request(Method::POST, path).json(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value, Refused> {
        self.sent(self.request(Method::DELETE, path)).await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_error_says_what_the_server_said_in_either_shape() {
        let body = json!({ "error": { "code": "x", "message": "Sign in to continue." } });
        assert_eq!(told(StatusCode::UNAUTHORIZED, &body), "Sign in to continue.");
        assert_eq!(told(StatusCode::BAD_REQUEST, &json!({ "error": "no" })), "no");
        assert!(told(StatusCode::BAD_GATEWAY, &Value::Null).contains("502"));
    }
}
