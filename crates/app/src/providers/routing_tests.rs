use std::sync::Arc;

use domain::billing::{AccountLimits, PlanLimits, PlanUsage, PlanWindow};
use domain::data_policy::Requires;
use domain::provider::ModelProvider;
use domain::routing_rules::{Facts, RoutingBook};

use super::*;
use crate::providers::{InMemoryProviderStore, ProviderStore};
use crate::secrets::InMemorySecretStore;

const KEYED: ModelProvider = ModelProvider::new("keyed");
const DEVICE: ModelProvider = ModelProvider::new("device-sub");

fn rig() -> ModelProviders {
    llm_providers::testing::install();
    let providers =
        ModelProviders::new(Arc::new(InMemoryProviderStore::default()), Arc::new(InMemorySecretStore::default()));
    providers.connect(KEYED, "sk-key-0123456789aaaa");
    providers.connect(
        DEVICE,
        r#"{"access_token":"a","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z","email":"a@x.io"}"#,
    );
    providers
}

fn reference(providers: &ModelProviders, provider: ModelProvider) -> String {
    let found = providers.routing_accounts().into_iter().find(|account| account.provider == provider);
    found.map(|account| account.id).expect("connected")
}

fn anywhere(requires: &Requires) -> Target<'_> {
    Target::anywhere(requires, KEYED)
}

#[test]
fn each_connected_account_is_listed_with_its_stable_id_and_its_way() {
    let providers = rig();
    let accounts = providers.routing_accounts();
    let keyed = accounts.iter().find(|account| account.provider == KEYED).expect("keyed");
    let device = accounts.iter().find(|account| account.provider == DEVICE).expect("device");
    assert!(!keyed.id.is_empty() && keyed.id != device.id && keyed.service, "{keyed:?}");
    assert!(keyed.former.starts_with("keyed:"), "{keyed:?}");
    assert_eq!((device.label.as_str(), device.service), ("a@x.io", false));
    assert!(providers.routed_key(&keyed.id).is_some());
    assert!(providers.account_label(&device.id).ends_with("a@x.io"));
    assert_eq!(providers.routing_accounts(), accounts, "the ids stay the same");
}

#[test]
fn an_account_saved_before_stable_ids_gets_one_once() {
    llm_providers::testing::install();
    let store = Arc::new(InMemoryProviderStore::default());
    let old = domain::provider::ProviderAccount {
        label: "…aaaa".into(),
        since_unix: 1,
        id: String::new(),
        lapsed: false,
        way: String::new(),
        handle: String::new(),
    };
    store.update(&mut |book| book.connect(KEYED, old.clone())).expect("an old account");
    let providers = ModelProviders::new(store.clone(), Arc::new(InMemorySecretStore::default()));
    let first = providers.routing_accounts();
    assert_eq!((first.len(), first[0].former.as_str()), (1, "keyed:…aaaa"));
    assert_eq!(store.load().expect("read").accounts(KEYED)[0].handle, first[0].id, "the id is kept");
    assert_eq!(providers.routing_accounts()[0].id, first[0].id);
}

#[test]
fn the_last_plan_usage_read_marks_the_account_and_a_key_has_none() {
    let providers = rig();
    let requires = Requires::default();
    let device = reference(&providers, DEVICE);
    assert_eq!(providers.standing(&device, anywhere(&requires)).used(None), None, "nothing read yet");
    let window = |id: &str, used| PlanWindow {
        id: id.into(),
        label: id.to_uppercase(),
        used_percent: used,
        resets_at: None,
        starts_at: None,
    };
    let usage = PlanUsage { plan: None, windows: vec![window("a", 40.0), window("b", 93.0)] };
    providers.remember_limits(&[AccountLimits {
        provider: DEVICE,
        account: "a@x.io".into(),
        limits: PlanLimits::Known(usage),
    }]);
    let standing = providers.standing(&device, anywhere(&requires));
    assert_eq!((standing.used(None), standing.used(Some("a"))), (Some(93.0), Some(40.0)), "each window is kept");
    let listed = providers.routing_accounts().into_iter().find(|account| account.id == device).expect("listed");
    let ids: Vec<(&str, &str)> = listed.windows.iter().map(|w| (w.id.as_str(), w.label.as_str())).collect();
    assert_eq!(ids, [("a", "A"), ("b", "B")]);
    assert_eq!(providers.standing(&reference(&providers, KEYED), anywhere(&requires)).used(None), None);
    let elsewhere = Target::only(&requires, KEYED);
    assert!(providers.standing(&device, elsewhere).elsewhere);
    assert!(providers.standing("keyed:gone", anywhere(&requires)).missing);
}

#[test]
fn a_rotating_rule_moves_on_only_when_a_run_takes_its_turn() {
    let providers = rig();
    let first = reference(&providers, KEYED);
    let second = reference(&providers, DEVICE);
    let text = format!(
        r#"{{"rules":[{{"id":"r","use":[{{"account":"{first}"}},{{"account":"{second}"}}],"spread":"rotate"}}]}}"#
    );
    let book: RoutingBook = serde_json::from_str(&text).expect("book");
    let requires = Requires::default();
    let target = |_: Option<&str>| anywhere(&requires);
    let tried = || providers.route(&book, &Facts::default(), &target).expect("routed");
    assert_eq!(tried().accounts[0], first);
    assert_eq!(tried().accounts[0], first, "reading the route does not take a turn");
    providers.advance(&tried().rotated);
    assert_eq!(tried().accounts[0], second);
}

#[test]
fn an_account_serves_the_rule_s_model_or_the_one_asked_or_its_provider_s_model_for_the_tier() {
    let providers = rig();
    let requires = Requires::default();
    let far = ModelProvider::new("keyed-too");
    let asked = |model: Option<&str>, tier: Option<&str>| Target {
        model: model.map(str::to_owned),
        wanted: Some("m".into()),
        tier: tier.map(str::to_owned),
        ..Target::anywhere(&requires, KEYED)
    };
    assert_eq!(providers.serving(KEYED, "", &asked(None, Some("main"))).as_deref(), Some("m"));
    assert_eq!(providers.serving(far, "", &asked(None, Some("main"))).as_deref(), Some("keyed-too:big-too"));
    assert_eq!(providers.serving(far, "", &asked(None, None)), None, "nothing it can serve");
    assert_eq!(
        providers.serving(far, "", &asked(Some("keyed:x"), Some("main"))),
        None,
        "the rule's model is elsewhere"
    );
    assert_eq!(providers.serving(far, "", &asked(Some("keyed-too:y"), None)).as_deref(), Some("keyed-too:y"));
    let elsewhere = providers.standing(&reference(&providers, DEVICE), asked(None, Some("main")));
    assert!(elsewhere.elsewhere, "a provider with no model for the tier is skipped");
}

struct Counted(std::sync::Mutex<Vec<String>>);

impl crate::providers::ModelCatalog for Counted {
    fn models(
        &self,
        provider: ModelProvider,
        key: domain::provider::ProviderKey,
    ) -> Result<Vec<domain::ModelOption>, String> {
        let secret = key.secret().to_owned();
        let mut asked = self.0.lock().map_err(|_| "poisoned".to_owned())?;
        asked.push(secret.clone());
        let own = if secret.contains("one@") { "one-model" } else { "two-model" };
        let later = if asked.len() > 2 { "later-small" } else { "own-small" };
        Ok([" ", own, later].map(|id| domain::ModelOption::new(id, id).served_by(provider)).to_vec())
    }
}

const LISTED: ModelProvider = ModelProvider::new("browser-sub");

fn listing(clock: Arc<std::sync::atomic::AtomicU64>) -> (Arc<Counted>, ModelProviders, Vec<String>) {
    let counted = Arc::new(Counted(std::sync::Mutex::default()));
    let providers =
        rig().with_catalog(counted.clone()).with_clock(move || clock.load(std::sync::atomic::Ordering::SeqCst));
    let signed = |email: &str| {
        format!(r#"{{"access_token":"a","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z","email":"{email}"}}"#)
    };
    providers.connect(LISTED, &signed("one@x.io"));
    providers.connect(LISTED, &signed("two@x.io"));
    let ids: Vec<String> = providers
        .routing_accounts()
        .into_iter()
        .filter(|account| account.provider == LISTED)
        .map(|account| account.id)
        .collect();
    (counted, providers, ids)
}

fn reads(counted: &Counted) -> usize {
    counted.0.lock().map(|asked| asked.len()).unwrap_or_default()
}

#[test]
fn an_account_of_a_provider_that_takes_tiers_from_its_catalog_serves_the_first_model_it_lists() {
    let (counted, providers, ids) = listing(Arc::default());
    let requires = Requires::default();
    let tier =
        |tier: Option<&str>| Target { tier: tier.map(str::to_owned), last: Some("m".into()), ..anywhere(&requires) };
    let served: Vec<Option<String>> =
        ids.iter().map(|id| providers.serving_account(id, &tier(Some("explore")))).collect();
    assert_eq!(
        served,
        [Some("browser-sub:one-model".into()), Some("browser-sub:two-model".into())],
        "each account's own"
    );
    assert!(!providers.standing(&ids[0], tier(Some("explore"))).elsewhere);
    assert_eq!(providers.serving_account(&ids[0], &tier(None)), None, "a last model the account does not list");
    assert_eq!(reads(&counted), 2, "each catalog is read once");
    let device = reference(&providers, DEVICE);
    assert!(
        providers.standing(&device, tier(Some("explore"))).elsewhere,
        "a provider that does not declare it is skipped"
    );
}

#[test]
fn the_provider_picks_the_tier_s_model_from_the_account_s_catalog() {
    let (_, providers, ids) = listing(Arc::default());
    let requires = Requires::default();
    let tier = |tier: &str| Target { tier: Some(tier.into()), ..anywhere(&requires) };
    assert_eq!(providers.serving_account(&ids[0], &tier("small")).as_deref(), Some("browser-sub:own-small"));
    assert_eq!(providers.serving_account(&ids[0], &tier("main")).as_deref(), Some("browser-sub:one-model"));
}

#[test]
fn the_account_s_catalog_is_read_again_once_it_is_old_or_the_provider_lists_its_models() {
    let clock = Arc::new(std::sync::atomic::AtomicU64::new(1_000));
    let (counted, providers, ids) = listing(clock.clone());
    let requires = Requires::default();
    let small = Target { tier: Some("small".into()), ..anywhere(&requires) };
    assert_eq!(providers.serving_account(&ids[0], &small).as_deref(), Some("browser-sub:own-small"));
    clock.store(1_299, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(providers.serving_account(&ids[0], &small).as_deref(), Some("browser-sub:own-small"));
    assert_eq!(reads(&counted), 1);
    clock.store(1_300, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(providers.serving_account(&ids[0], &small).as_deref(), Some("browser-sub:own-small"));
    assert_eq!(reads(&counted), 2, "an old catalog is read again");
    providers.serving_account(&ids[1], &small);
    providers.remember_models(LISTED, &[]);
    assert_eq!(providers.serving_account(&ids[0], &small).as_deref(), Some("browser-sub:later-small"));
    assert_eq!(reads(&counted), 4, "listing the provider's models drops what was kept");
}

#[test]
fn a_bare_model_fits_a_provider_that_serves_what_it_lists_only_when_the_account_lists_it() {
    let (_, providers, ids) = listing(Arc::default());
    let requires = Requires::default();
    let asked = |model: &str| Target { model: Some(model.into()), ..anywhere(&requires) };
    assert_eq!(providers.serving_account(&ids[0], &asked("one-model")).as_deref(), Some("one-model"));
    assert_eq!(providers.serving_account(&ids[0], &asked("two-model")), None, "the other account's model");
    assert!(providers.standing(&ids[0], asked("acme-opus-5-5")).elsewhere, "another provider's model");
    assert_eq!(providers.serving(LISTED, "", &asked("acme-opus-5-5")).as_deref(), Some("acme-opus-5-5"));
    let wanted = Target { wanted: Some("two-model".into()), last: Some("one-model".into()), ..anywhere(&requires) };
    assert_eq!(providers.serving_account(&ids[0], &wanted).as_deref(), Some("one-model"));
}
