use crate::{Provider, ProviderError};
use domain::ModelProvider;
use domain::provider::ProviderInfo;

type Found = &'static [&'static crate::scripted::ScriptedProvider];

static FOUND: std::sync::RwLock<Option<Found>> = std::sync::RwLock::new(None);

fn discovered(former: Found) -> Found {
    let (found, failed) = crate::scripted::attempted(content::folder().as_deref(), &content::config::read);
    let mut kept: Vec<&'static crate::scripted::ScriptedProvider> =
        found.into_iter().map(|provider| &*Box::leak(Box::new(provider))).collect();
    let still = former.iter().filter(|known| failed.iter().any(|entry| entry == known.entry()));
    kept.extend(still.copied());
    Box::leak(kept.into_boxed_slice())
}

fn loaded() -> Found {
    if let Some(found) = *FOUND.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
        return found;
    }
    let mut held = FOUND.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    held.get_or_insert_with(|| discovered(&[]))
}

pub fn builtin() -> Vec<&'static dyn Provider> {
    loaded().iter().map(|provider| *provider as &'static dyn Provider).collect()
}

pub fn reload() -> usize {
    let former = FOUND.read().unwrap_or_else(std::sync::PoisonError::into_inner).unwrap_or(&[]);
    let fresh = discovered(former);
    *FOUND.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fresh);
    let gone = former.iter().filter(|known| !fresh.iter().any(|kept| std::ptr::eq(*kept, **known)));
    for provider in gone {
        provider.retire();
    }
    fresh.len()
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
pub fn install_fixtures() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    for name in ["maker", "other", "reseller"] {
        let entry = format!("{}{name}/{}", crate::scripted::FOLDER, crate::scripted::ENTRY);
        install_scripted(&root, &entry).unwrap_or_else(|error| panic!("the fixture provider {name}: {error}"));
    }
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
    let mut all = builtin();
    all.extend(installed());
    all.sort_by_key(|provider| provider.rank());
    all
}

pub fn find(provider: ModelProvider) -> Option<&'static dyn Provider> {
    builtin()
        .into_iter()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &std::path::Path, path: &str, text: &str) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap_or(root)).unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(file, text).unwrap_or_else(|error| panic!("{error}"));
    }

    #[test]
    fn the_built_in_providers_are_those_of_the_linked_folders_in_rank_order() {
        let base = std::env::temp_dir().join(format!("linked-providers-{}", uuid::Uuid::new_v4()));
        let shared = r#"import { usd } from "sdk/providers/index.ts";
export const RATES = { "tiny-1": usd(1, 2, 0.1, 1.25) };"#;
        write(&base, "first/providers/shared/rates.ts", shared);
        let second = r#"import { RATES } from "../shared/rates.ts";
export function provider() { return { id: "second-sub", name: "Second", rank: 20, slot: "0x2", wire: "messages", prices: RATES }; }"#;
        write(&base, "first/providers/second/index.ts", second);
        let first = r#"export function provider() { return { id: "first-sub", name: "First", rank: 10, slot: "0x1", wire: "messages" }; }"#;
        write(&base, "other/providers/first/index.ts", first);
        assert_eq!(content::use_links(vec![base.join("first"), base.join("other")]), Ok(()));
        let ids: Vec<&str> = all().iter().map(|provider| provider.id()).collect();
        let priced = find(ModelProvider::new("second-sub")).map(|found| found.prices().is_empty());
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(ids, ["first-sub", "second-sub"]);
        assert_eq!(priced, Some(false), "a linked provider imports the SDK and its own folder's files");
    }

    #[test]
    fn a_provider_that_stops_loading_keeps_its_last_version_until_it_loads_again_or_leaves() {
        let base = std::env::temp_dir().join(format!("reloaded-providers-{}", uuid::Uuid::new_v4()));
        let named = |name: &str| format!(r#"export function provider() {{ return {{ id: "kept-sub", name: "{name}", rank: 10, slot: "0x1" }}; }}"#);
        let path = "only/providers/kept/index.ts";
        write(&base, path, &named("One"));
        assert_eq!(content::use_links(vec![base.join("only")]), Ok(()));
        let shown = || name(ModelProvider::new("kept-sub"));
        assert_eq!(shown(), "One");
        write(&base, path, "export function provider( {");
        assert_eq!((reload(), shown()), (1, "One".to_owned()));
        write(&base, path, &named("Two"));
        assert_eq!((reload(), shown()), (1, "Two".to_owned()));
        let _ = std::fs::remove_dir_all(base.join("only/providers"));
        assert_eq!(content::relink(vec![base.join("only")]), 1);
        assert_eq!(reload(), 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn with_nothing_linked_there_is_no_provider_and_the_engine_says_so() {
        assert!(builtin().is_empty(), "the platform ships no provider of its own");
        assert!(infos().is_empty());
        let unset = not_connected(ModelProvider::new(""), "");
        assert!(unset.starts_with("no provider is set for the chosen model"), "{unset}");
    }

    #[test]
    fn every_built_in_provider_has_its_own_id_rank_and_secret_slot() {
        let mut all = builtin();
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
    fn an_unknown_provider_is_named_by_its_id_and_cannot_be_used() {
        let unknown = ModelProvider::new("nobody");
        assert_eq!(name(unknown), "nobody");
        assert!(get(unknown).is_err());
    }

    #[test]
    fn a_missing_connection_always_names_the_provider_or_the_model() {
        let unset = not_connected(ModelProvider::new(""), "orb-x");
        let unnamed = not_connected(ModelProvider::new(" "), "");
        let known = not_connected(ModelProvider::new("nobody"), "m-1");

        assert!(unset.starts_with("no provider is set for the model `orb-x`"), "{unset}");
        assert!(unnamed.starts_with("no provider is set for the chosen model"), "{unnamed}");
        assert!(known.starts_with("nobody is not connected, and the model `m-1` needs it"), "{known}");
        assert_eq!(name(ModelProvider::new("")), "no provider");
    }
}
