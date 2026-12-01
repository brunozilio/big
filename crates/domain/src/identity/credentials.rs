#[derive(Clone, Default, PartialEq, Eq)]
pub struct RunCredentials {
    pub model: Option<crate::provider::ProviderKey>,
    pub model_pool: Vec<PoolAccount>,
    pub model_refusal: Option<String>,
    pub model_rule: Option<String>,
    pub pinned: Vec<PinnedModel>,
    pub other_models: Vec<OtherProvider>,
    pub mcp: Vec<crate::mcp::LocalMcp>,
    pub remote_mcp: Vec<crate::mcp::RemoteMcp>,
    pub client: u64,
    pub mcp_tokens: Option<McpSignIns>,
    pub reads: Option<crate::label::SessionReads>,
    pub exposed: Option<crate::label::SessionReads>,
    pub computer: Option<crate::computer::Computer>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PoolAccount {
    pub label: String,
    pub key: crate::provider::ProviderKey,
    pub model: crate::ModelOption,
    pub rule: Option<String>,
}

impl PoolAccount {
    pub fn new(label: &str, key: crate::provider::ProviderKey, model: &crate::ModelOption) -> Self {
        Self { label: label.to_owned(), key, model: model.clone(), rule: None }
    }
}

impl std::fmt::Debug for PoolAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PoolAccount")
            .field("label", &self.label)
            .field("model", &self.model.id)
            .field("provider", &self.model.provider)
            .field("rule", &self.rule)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct OtherProvider {
    pub provider: crate::ModelProvider,
    pub key: crate::provider::ProviderKey,
    pub rule: Option<String>,
}

impl std::fmt::Debug for OtherProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OtherProvider").field("provider", &self.provider).field("rule", &self.rule).finish()
    }
}

impl OtherProvider {
    pub fn new(provider: crate::ModelProvider, key: crate::provider::ProviderKey) -> Self {
        Self { provider, key, rule: None }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PinnedModel {
    pub model: String,
    pub provider: crate::ModelProvider,
    pub accounts: Vec<PoolAccount>,
    pub refusal: Option<String>,
}

impl std::fmt::Debug for PinnedModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinnedModel")
            .field("model", &self.model)
            .field("provider", &self.provider)
            .field("accounts", &self.accounts)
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
            .field("model_pool", &self.model_pool)
            .field("model_rule", &self.model_rule)
            .field("pinned", &self.pinned.iter().map(|pinned| pinned.model.as_str()).collect::<Vec<_>>())
            .field("other_models", &self.other_models.iter().map(|other| other.provider).collect::<Vec<_>>())
            .field("mcp", &self.mcp)
            .field("remote_mcp", &self.remote_mcp)
            .field("client", &self.client)
            .field("computer", &self.computer)
            .field("mcp_tokens", &self.mcp_tokens.is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_key_never_prints() {
        let other =
            OtherProvider::new(crate::ModelProvider::new("acme"), crate::provider::ProviderKey::new("sk-other-secret"));
        let pooled = crate::ModelOption::new("m", "M");
        let credentials = RunCredentials {
            model: Some(crate::provider::ProviderKey::new("sk-ant-secret")),
            model_pool: vec![PoolAccount::new("a", crate::provider::ProviderKey::new("sk-pool-secret"), &pooled)],
            other_models: vec![other],
            ..Default::default()
        };
        let shown = format!("{credentials:?}");
        assert!(!shown.contains("secret") && shown.contains("acme"), "{shown}");
    }
}
