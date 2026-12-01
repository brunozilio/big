use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use super::bridge::{Answers, Script, invoke};
use super::host::{Local, Online};
use super::sessions::McpSessions;
use crate::error::ActionError;
use crate::http::Http;
use crate::provider::SecretSource;

pub const READ: &str = "secret";
pub const ENVIRONMENT: &str = "secretEnvironment";
pub const HOLDS: &str = "holdsSecret";

#[derive(Debug)]
pub struct ScriptedSecrets {
    pub script: Script,
    pub sessions: Arc<McpSessions>,
}

#[async_trait]
impl SecretSource for ScriptedSecrets {
    async fn secret(&self, http: &dyn Http, reference: &str) -> Result<String, ActionError> {
        let input = json!({ "reference": reference, "environment": super::objects::environment(&self.script, ENVIRONMENT)? });
        let online = Online::pooled(&self.script, http, Arc::clone(&self.sessions), &input)?;
        let answers: Arc<dyn Answers> = Arc::new(Local);
        let value = invoke(&self.script, answers, &online, READ, input).await?;
        value.as_str().map(str::to_owned).ok_or_else(|| ActionError::decode("the secret is not text"))
    }

    fn holds(&self, reference: &str) -> bool {
        if self.script.kind(HOLDS) != "function" {
            return false;
        }
        let input = json!({ "reference": reference });
        let answer = self.script.invoke_here(HOLDS, &input, Arc::new(Local));
        match answer {
            Ok(value) => value.as_bool().unwrap_or(false),
            Err(error) => {
                tracing::warn!(error = %error.message, "the connector could not say whether it holds a secret");
                false
            }
        }
    }
}
