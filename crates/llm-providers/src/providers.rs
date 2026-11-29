use crate::{Provider, ProviderError};
use domain::ModelProvider;
use domain::provider::ProviderInfo;

pub fn builtin() -> &'static [&'static dyn Provider] {
    static FOUND: std::sync::OnceLock<Vec<&'static dyn Provider>> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| {
        let found = crate::scripted::discover().into_iter().map(|provider| {
            let leaked: &'static crate::scripted::ScriptedProvider = Box::leak(Box::new(provider));
            leaked as &'static dyn Provider
        });
        found.collect()
    })
}

#[cfg(test)]
pub(crate) mod testing;

#[cfg(any(test, feature = "test-support"))]
static INSTALLED: std::sync::RwLock<Vec<&'static dyn Provider>> = std::sync::RwLock::new(Vec::new());

#[cfg(any(test, feature = "test-support"))]
pub fn install_testing() {
    crate::testing::install();
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn install(providers: &[&'static dyn Provider]) {
    let mut installed = INSTALLED.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    for provider in providers {
        if !installed.iter().any(|known| known.id() == provider.id()) {
            installed.push(*provider);
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn install_scripted(root: &std::path::Path, entry: &str) -> Result<(), String> {
    let loaded = crate::scripted::ScriptedProvider::load_in(Some(root), entry)?;
    let leaked: &'static crate::scripted::ScriptedProvider = Box::leak(Box::new(loaded));
    install(&[leaked]);
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
fn installed() -> Vec<&'static dyn Provider> {
    INSTALLED.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

#[cfg(not(any(test, feature = "test-support")))]
fn installed() -> Vec<&'static dyn Provider> {
    Vec::new()
}

pub fn all() -> Vec<&'static dyn Provider> {
    let mut all = builtin().to_vec();
    all.extend(installed());
    all.sort_by_key(|provider| provider.rank());
    all
}

pub fn find(provider: ModelProvider) -> Option<&'static dyn Provider> {
    builtin()
        .iter()
        .copied()
        .find(|known| known.id() == provider.id())
        .or_else(|| installed().into_iter().find(|known| known.id() == provider.id()))
}

pub fn get(provider: ModelProvider) -> Result<&'static dyn Provider, ProviderError> {
    find(provider).ok_or_else(|| ProviderError::Invalid(format!("no provider is called {provider}")))
}

pub fn id(provider: &dyn Provider) -> ModelProvider {
    ModelProvider::new(provider.id())
}

pub fn infos() -> Vec<ProviderInfo> {
    all()
        .into_iter()
        .map(|provider| ProviderInfo {
            provider: id(provider),
            name: provider.name().to_owned(),
            label: provider.label().to_owned(),
            logo: provider.logo().to_owned(),
            access: provider.access(),
        })
        .collect()
}

pub fn name(provider: ModelProvider) -> String {
    if provider.id().trim().is_empty() {
        return "no provider".to_owned();
    }
    find(provider).map_or_else(|| provider.id().to_owned(), |known| known.name().to_owned())
}

pub fn not_connected(provider: ModelProvider, model: &str) -> String {
    let model = if model.trim().is_empty() { "the chosen model".to_owned() } else { format!("the model `{model}`") };
    if provider.id().trim().is_empty() {
        return format!(
            "no provider is set for {model}: pick a model of a connected provider, or run `{} login`",
            brand::COMMAND
        );
    }
    format!("{} is not connected, and {model} needs it: run `{} login`", name(provider), brand::COMMAND)
}

const UNDECLARED_OUTPUT_LIMIT: u64 = 8192;

pub(crate) fn output_limit(model: Option<&domain::ModelOption>, body: &serde_json::Value) -> u64 {
    let declared = model.and_then(|model| model.capabilities.as_ref()).and_then(|caps| caps.max_output_tokens);
    match (declared.map(u64::from), body["max_tokens"].as_u64()) {
        (Some(declared), Some(asked)) => declared.min(asked),
        (Some(declared), None) => declared,
        (None, _) => UNDECLARED_OUTPUT_LIMIT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_providers_are_these_in_this_order() {
        let ids: Vec<&str> = builtin().iter().map(|provider| provider.id()).collect();
        let mut expected = vec![
            "antigravity-subscription",
            "openai-subscription",
            "claude-subscription",
            "copilot-subscription",
            "grok-subscription",
            "kiro-subscription",
        ];
        if cfg!(feature = "local-models") {
            expected.push("llamacpp-local");
        }
        assert_eq!(ids, expected);
    }

    #[test]
    fn every_built_in_provider_has_its_own_id_rank_and_secret_slot() {
        let mut all = builtin().to_vec();
        all.sort_by_key(|provider| provider.rank());
        let mut ids: Vec<_> = all.iter().map(|p| p.id()).collect();
        let mut slots: Vec<_> = all.iter().map(|p| p.slot()).collect();
        ids.dedup();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!((ids.len(), slots.len()), (all.len(), all.len()));
        assert!(all.windows(2).all(|pair| pair[0].rank() < pair[1].rank()));
    }

    #[test]
    fn every_provider_speaks_a_wire_the_engine_has() {
        for provider in builtin() {
            let http: std::sync::Arc<dyn crate::model::http::Http> =
                std::sync::Arc::new(crate::model::http::ScriptedHttp::new([]));
            assert!(
                crate::model::wires::open(provider.wire(None), http, None, *provider).is_some(),
                "{}",
                provider.id()
            );
        }
    }

    #[test]
    fn an_unknown_provider_is_named_by_its_id_and_cannot_be_used() {
        let unknown = ModelProvider::new("nobody");
        assert_eq!(name(unknown), "nobody");
        assert!(get(unknown).is_err());
    }

    #[test]
    fn a_missing_connection_always_names_the_provider_or_the_model() {
        let unset = not_connected(ModelProvider::new(""), "gpt-x");
        let unnamed = not_connected(ModelProvider::new(" "), "");
        let known = not_connected(ModelProvider::new("nobody"), "m-1");

        assert!(unset.starts_with("no provider is set for the model `gpt-x`"), "{unset}");
        assert!(unnamed.starts_with("no provider is set for the chosen model"), "{unnamed}");
        assert!(known.starts_with("nobody is not connected, and the model `m-1` needs it"), "{known}");
        assert_eq!(name(ModelProvider::new("")), "no provider");
    }
}
