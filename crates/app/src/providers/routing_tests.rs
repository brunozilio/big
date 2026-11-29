use std::sync::Arc;

use domain::billing::{AccountLimits, PlanLimits, PlanUsage, PlanWindow};
use domain::data_policy::Requires;
use domain::provider::ModelProvider;
use domain::routing_rules::{Facts, RoutingBook};

use super::*;
use crate::providers::InMemoryProviderStore;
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
    found.map(|account| account.reference).expect("connected")
}

fn anywhere(requires: &Requires) -> Target<'_> {
    Target { provider: None, requires, model: None }
}

#[test]
fn each_connected_account_is_listed_with_its_reference_and_its_way() {
    let providers = rig();
    let accounts = providers.routing_accounts();
    let keyed = accounts.iter().find(|account| account.provider == KEYED).expect("keyed");
    let device = accounts.iter().find(|account| account.provider == DEVICE).expect("device");
    assert!(keyed.reference.starts_with("keyed:") && keyed.service, "{keyed:?}");
    assert_eq!((device.label.as_str(), device.service), ("a@x.io", false));
    assert!(providers.routed_key(&keyed.reference).is_some());
    assert!(providers.account_label(&device.reference).ends_with("a@x.io"));
}

#[test]
fn the_last_plan_usage_read_marks_the_account_and_a_key_has_none() {
    let providers = rig();
    let requires = Requires::default();
    let device = reference(&providers, DEVICE);
    assert_eq!(providers.standing(&device, anywhere(&requires)).used, None, "nothing read yet");
    let window =
        |used| PlanWindow { id: "w".into(), label: "W".into(), used_percent: used, resets_at: None, starts_at: None };
    let usage = PlanUsage { plan: None, windows: vec![window(40.0), window(93.0)] };
    providers.remember_limits(&[AccountLimits {
        provider: DEVICE,
        account: "a@x.io".into(),
        limits: PlanLimits::Known(usage),
    }]);
    assert_eq!(providers.standing(&device, anywhere(&requires)).used, Some(93.0));
    let listed = providers.routing_accounts().into_iter().find(|account| account.reference == device);
    assert_eq!(listed.and_then(|account| account.used), Some(93.0));
    assert_eq!(providers.standing(&reference(&providers, KEYED), anywhere(&requires)).used, None);
    let elsewhere = Target { provider: Some(KEYED), requires: &requires, model: None };
    assert!(providers.standing(&device, elsewhere).elsewhere);
    assert!(providers.standing("keyed:gone", anywhere(&requires)).missing);
}

#[test]
fn a_rotating_rule_moves_on_only_when_a_run_takes_its_turn() {
    let providers = rig();
    let first = reference(&providers, KEYED);
    let second = reference(&providers, DEVICE);
    let text = format!(r#"{{"rules":[{{"id":"r","use":["{first}","{second}"],"spread":"rotate"}}]}}"#);
    let book: RoutingBook = serde_json::from_str(&text).expect("book");
    let requires = Requires::default();
    let target = |_: Option<&str>| anywhere(&requires);
    let tried = || providers.route(&book, &Facts::default(), &target).expect("routed");
    assert_eq!(tried().accounts[0], first);
    assert_eq!(tried().accounts[0], first, "reading the route does not take a turn");
    providers.advance(&tried().rotated);
    assert_eq!(tried().accounts[0], second);
}
