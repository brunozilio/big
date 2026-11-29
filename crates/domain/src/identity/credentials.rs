#[derive(Clone, Default, PartialEq, Eq)]
pub struct RunCredentials {
    pub model: Option<crate::provider::ProviderKey>,
    pub model_pool: Vec<crate::provider::ProviderKey>,
    pub model_accounts: Vec<String>,
    pub model_refusal: Option<String>,
    pub model_rule: Option<String>,
    pub pinned: Vec<PinnedModel>,
    pub other_models: Vec<(crate::ModelProvider, crate::provider::ProviderKey)>,
    pub mcp: Vec<crate::mcp::LocalMcp>,
    pub remote_mcp: Vec<crate::mcp::RemoteMcp>,
    pub client: u64,
    pub mcp_tokens: Option<McpSignIns>,
    pub reads: Option<crate::label::SessionReads>,
    pub exposed: Option<crate::label::SessionReads>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PinnedModel {
    pub model: String,
    pub provider: crate::ModelProvider,
    pub accounts: Vec<(String, crate::provider::ProviderKey)>,
    pub refusal: Option<String>,
}

impl std::fmt::Debug for PinnedModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinnedModel")
            .field("model", &self.model)
            .field("provider", &self.provider)
            .field("accounts", &self.accounts.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>())
            .field("refusal", &self.refusal)
            .finish()
    }
}

pub trait McpTokenSource: Send + Sync {
    fn token(&self, server_url: &str) -> Option<String>;
}

#[derive(Clone)]
pub struct McpSignIns(pub std::sync::Arc<dyn McpTokenSource>);

impl PartialEq for McpSignIns {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for McpSignIns {}

impl std::fmt::Debug for McpSignIns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("McpSignIns")
    }
}

impl std::fmt::Debug for RunCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunCredentials")
            .field("model", &self.model.is_some())
            .field("model_pool", &self.model_pool.len())
            .field("model_rule", &self.model_rule)
            .field("pinned", &self.pinned.iter().map(|pinned| pinned.model.as_str()).collect::<Vec<_>>())
            .field("other_models", &self.other_models.iter().map(|(provider, _)| *provider).collect::<Vec<_>>())
            .field("mcp", &self.mcp)
            .field("remote_mcp", &self.remote_mcp)
            .field("client", &self.client)
            .field("mcp_tokens", &self.mcp_tokens.is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_key_never_prints() {
        let other = (crate::ModelProvider::new("acme"), crate::provider::ProviderKey::new("sk-other-secret"));
        let credentials = RunCredentials {
            model: Some(crate::provider::ProviderKey::new("sk-ant-secret")),
            model_pool: vec![crate::provider::ProviderKey::new("sk-pool-secret")],
            other_models: vec![other],
            ..Default::default()
        };
        let shown = format!("{credentials:?}");
        assert!(!shown.contains("secret") && shown.contains("acme"), "{shown}");
    }
}
