use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientIdentity {
    pub user_agent: Option<String>,
    pub oauth_client_name: Option<String>,
    pub mcp_client: Option<McpClientInfo>,
}

fn sendable(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

impl ClientIdentity {
    pub fn read(declared: &Value) -> Result<Self, String> {
        if declared.is_null() {
            return Ok(Self::default());
        }
        let identity: Self = serde_json::from_value(declared.clone())
            .map_err(|error| format!("the declared client identity does not read: {error}"))?;
        let info = identity.mcp_client.iter().flat_map(|info| [&info.name, &info.version]);
        let texts = identity.user_agent.iter().chain(&identity.oauth_client_name).chain(info);
        if let Some(text) = texts.into_iter().find(|text| !sendable(text)) {
            return Err(format!("the declared client identity has a text that cannot be sent: {text:?}"));
        }
        Ok(identity)
    }

    pub fn user_agent(&self) -> String {
        self.user_agent.clone().unwrap_or_else(brand::user_agent)
    }

    pub fn oauth_client_name(&self) -> String {
        self.oauth_client_name.clone().unwrap_or_else(|| brand::NAME.to_owned())
    }

    pub fn mcp_client(&self) -> Value {
        match &self.mcp_client {
            Some(info) => json!({ "name": info.name, "version": info.version }),
            None => json!({ "name": brand::NAME, "version": brand::VERSION }),
        }
    }

    pub fn headers(&self, given: &[(String, String)]) -> Vec<(String, String)> {
        let mut headers = given.to_vec();
        if !headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("user-agent")) {
            headers.push(("User-Agent".to_owned(), self.user_agent()));
        }
        headers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_declared_is_the_product_with_its_version() {
        let identity = ClientIdentity::read(&Value::Null).expect("identity");
        assert_eq!(identity.user_agent(), brand::user_agent());
        assert_eq!(identity.oauth_client_name(), brand::NAME);
        assert_eq!(identity.mcp_client(), json!({ "name": brand::NAME, "version": brand::VERSION }));
        assert_eq!(identity.headers(&[]), [("User-Agent".to_owned(), brand::user_agent())]);
    }

    #[test]
    fn each_declared_part_stands_alone_and_a_given_header_stays() {
        let declared = json!({ "userAgent": "Other/2", "mcpClient": { "name": "Other", "version": "2" } });
        let identity = ClientIdentity::read(&declared).expect("identity");
        assert_eq!(identity.user_agent(), "Other/2");
        assert_eq!(identity.oauth_client_name(), brand::NAME);
        assert_eq!(identity.mcp_client(), json!({ "name": "Other", "version": "2" }));
        let given = [("user-agent".to_owned(), "Mine/1".to_owned())];
        assert_eq!(identity.headers(&given), given);
    }

    #[test]
    fn a_text_that_cannot_be_sent_or_an_unknown_part_is_refused() {
        for declared in [
            json!({ "userAgent": "a\r\nx-injected: 1" }),
            json!({ "oauthClientName": " " }),
            json!({ "mcpClient": { "name": "Other" } }),
            json!({ "browser": "Other" }),
            json!("Other"),
        ] {
            assert!(ClientIdentity::read(&declared).is_err(), "{declared}");
        }
    }
}
