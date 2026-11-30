use std::sync::Arc;

use async_trait::async_trait;
use domain::Language;
use domain::client::ClientIdentity;
use jiff::Timestamp;
use serde_json::{Map, Value, json};

use super::bridge::Script;
use super::host::Local;
use crate::error::ActionError;
use crate::http::{Http, HttpRequest, HttpResponse};
use crate::oauth::{DeviceApp, DeviceSignIn, Grant, Polled, Started};

pub const EXPORT: &str = "identity";

#[derive(Debug, Clone, Default)]
pub enum Declared {
    #[default]
    Product,
    Fixed(ClientIdentity),
    Asked,
}

impl Declared {
    pub fn by(script: &Script) -> Result<Declared, String> {
        match script.kind(EXPORT).as_str() {
            "undefined" => Ok(Declared::Product),
            "function" => Ok(Declared::Asked),
            _ => {
                let declared = script.invoke_here(EXPORT, &json!({}), Arc::new(Local)).map_err(|error| error.message)?;
                ClientIdentity::read(&declared).map(Declared::Fixed)
            }
        }
    }
}

fn settings_of(input: &Value) -> Value {
    let sources = [&input["grant"]["extra"], &input["state"], &input["creds"]["settings"]];
    let fields = sources.into_iter().filter_map(Value::as_object).flatten();
    Value::Object(fields.map(|(name, value)| (name.clone(), value.clone())).collect::<Map<String, Value>>())
}

impl Script {
    pub fn identity_for(&self, input: &Value) -> Result<ClientIdentity, ActionError> {
        self.identity_with(&settings_of(input))
    }

    pub fn identity_with(&self, settings: &Value) -> Result<ClientIdentity, ActionError> {
        match &self.identity {
            Declared::Product => Ok(ClientIdentity::default()),
            Declared::Fixed(identity) => Ok(identity.clone()),
            Declared::Asked => {
                let declared = self.invoke_here(EXPORT, &json!({ "settings": settings }), Arc::new(Local))?;
                ClientIdentity::read(&declared).map_err(ActionError::permanent)
            }
        }
    }
}

#[derive(Debug)]
pub struct Named<'a> {
    inner: &'a dyn Http,
    user_agent: Option<String>,
}

impl<'a> Named<'a> {
    pub fn new(inner: &'a dyn Http, identity: &ClientIdentity) -> Named<'a> {
        Named { inner, user_agent: identity.user_agent.clone() }
    }
}

#[async_trait]
impl Http for Named<'_> {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, ActionError> {
        match &self.user_agent {
            Some(agent) if request.header_value("user-agent").is_none() => {
                self.inner.send(request.header("user-agent", agent.clone())).await
            }
            _ => self.inner.send(request).await,
        }
    }
}

#[derive(Debug)]
pub struct NamedDevice {
    pub app: DeviceApp,
    pub script: Script,
}

impl NamedDevice {
    fn http<'a>(&self, http: &'a dyn Http) -> Result<Named<'a>, ActionError> {
        Ok(Named::new(http, &self.script.identity_with(&json!({}))?))
    }
}

#[async_trait]
impl DeviceSignIn for NamedDevice {
    fn name(&self) -> &str {
        &self.app.client_id
    }

    async fn start(&self, http: &dyn Http, _fields: &Value, _language: Language) -> Result<Started, ActionError> {
        let code = self.app.start(&self.http(http)?).await?;
        Ok(Started { code, carried: Value::Null, capture: Vec::new(), rename: Vec::new(), captured: Value::Null })
    }

    async fn poll(&self, http: &dyn Http, started: &Started, now: Timestamp) -> Result<Polled, ActionError> {
        self.app.poll(&self.http(http)?, &started.code.device_code, now).await
    }

    async fn refresh(&self, http: &dyn Http, grant: &Grant, now: Timestamp) -> Result<Grant, ActionError> {
        let refresh = grant.refresh_token.as_deref().ok_or_else(|| ActionError::auth("there is no refresh token"))?;
        self.app.refresh(&self.http(http)?, refresh, now).await
    }
}
