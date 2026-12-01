use std::sync::Arc;

use crate::api::ProviderEvent;
use domain::provider::ProviderAccount;

use super::*;
use crate::providers::InMemoryProviderStore;
use crate::secrets::{InMemorySecretStore, SecretStore};

const KEYED: ModelProvider = ModelProvider::new("keyed");
const DEVICE: ModelProvider = ModelProvider::new("device-sub");
const FIRST: &str = "sk-proj-0123456789aaaa";
const SECOND: &str = "sk-proj-0123456789bbbb";

fn rig() -> (ModelProviders, Arc<InMemorySecretStore>) {
    llm_providers::testing::install();
    let secrets = Arc::new(InMemorySecretStore::default());
    let providers =
        ModelProviders::new(Arc::new(InMemoryProviderStore::default()), secrets.clone()).with_clock(|| 1_000);
    (providers, secrets)
}

fn in_use(providers: &ModelProviders) -> String {
    let key = providers.key(KEYED).expect("key");
    Config::parse(agent_engine::providers::get(KEYED).expect("known"), key.current().expect("load").secret())
        .expect("config")
        .api_key
}

fn accounts(event: &Reply) -> Vec<ProviderAccount> {
    match event {
        Reply::Providers(ProviderEvent::Listed { providers }) => {
            providers.iter().find(|p| p.provider == KEYED).map(|p| p.accounts.clone()).unwrap_or_default()
        }
        other => panic!("expected the list, got {other:?}"),
    }
}

#[test]
fn a_second_key_is_a_second_account_and_the_one_in_use() {
    let (providers, _) = rig();
    providers.connect(KEYED, FIRST);
    let event = providers.connect(KEYED, SECOND);
    let labels: Vec<String> = accounts(&event).into_iter().map(|a| a.label).collect();
    assert_eq!(labels, ["…aaaa", "…bbbb"]);
    assert_eq!(in_use(&providers), SECOND);
}

#[test]
fn the_same_key_again_keeps_one_account() {
    let (providers, _) = rig();
    providers.connect(KEYED, FIRST);
    assert_eq!(accounts(&providers.connect(KEYED, FIRST)).len(), 1);
}

#[test]
fn removing_an_account_forgets_only_its_secret() {
    let (providers, secrets) = rig();
    providers.connect(KEYED, FIRST);
    providers.connect(KEYED, SECOND);
    let second = accounts(&providers.list()).remove(1);
    let event = providers.remove_account(KEYED, "2");
    assert_eq!(accounts(&event).len(), 1);
    assert!(secrets.get(slot(KEYED, &second.id)).is_ok_and(|kept| kept.is_none()));
    assert_eq!(in_use(&providers), FIRST);
}

#[test]
fn disconnecting_forgets_every_account_of_the_provider() {
    let (providers, secrets) = rig();
    providers.connect(KEYED, FIRST);
    providers.connect(KEYED, SECOND);
    let second = accounts(&providers.list()).remove(1);
    assert!(accounts(&providers.disconnect(KEYED)).is_empty());
    assert!(secrets.get(slot(KEYED, "")).is_ok_and(|kept| kept.is_none()));
    assert!(secrets.get(slot(KEYED, &second.id)).is_ok_and(|kept| kept.is_none()));
}

#[test]
fn a_subscription_account_is_named_by_its_email() {
    let (providers, _) = rig();
    let raw = |email: &str| {
        format!(r#"{{"access_token":"a","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z","email":"{email}"}}"#)
    };
    let provider = ModelProvider::new("device-sub");
    providers.connect(provider, &raw("a@x.io"));
    let event = providers.connect(provider, &raw("b@x.io"));
    let Reply::Providers(ProviderEvent::Listed { providers: listed }) = event else { panic!("listed") };
    let summary = listed.into_iter().find(|p| p.provider == provider).expect("device-sub");
    let labels: Vec<String> = summary.accounts.into_iter().map(|a| a.label).collect();
    assert_eq!(labels, ["a@x.io", "b@x.io"]);
}

fn device_accounts(reply: Reply) -> Vec<ProviderAccount> {
    let Reply::Providers(ProviderEvent::Listed { providers: listed }) = reply else { panic!("listed") };
    listed.into_iter().find(|p| p.provider == DEVICE).expect("device-sub").accounts
}

fn device(token: &str, named: &str, subject: Option<&str>) -> String {
    let subject = subject.map(|subject| format!(r#","subject":"{subject}""#)).unwrap_or_default();
    format!(r#"{{"access_token":"{token}","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z","email":"{named}"{subject}}}"#)
}

#[test]
fn accounts_of_one_name_stay_apart_when_the_provider_tells_them_apart() {
    let (providers, _) = rig();
    let labels = |reply| device_accounts(reply).into_iter().map(|a| a.label).collect::<Vec<_>>();
    providers.connect(DEVICE, &device("one", "shared", Some("u-1")));
    assert_eq!(labels(providers.connect(DEVICE, &device("two", "shared", Some("u-2")))), ["shared", "shared #2"]);
    assert_eq!(labels(providers.connect(DEVICE, &device("new", "shared", Some("u-2")))), ["shared", "shared #2"]);
    let kept = device_accounts(providers.list());
    let secret = |at: usize| providers.account_key(DEVICE, &kept[at].id).expect("key").secret().to_owned();
    assert!(secret(0).contains("one"), "the other account keeps its own credential");
    assert!(secret(1).contains("new"));
}

#[test]
fn an_account_the_provider_recognizes_keeps_its_place_under_a_new_name() {
    let (providers, _) = rig();
    let before = device_accounts(providers.connect(DEVICE, &device("one", "old", Some("u-1"))));
    let after = device_accounts(providers.connect(DEVICE, &device("two", "new@x.io", Some("u-1"))));
    assert_eq!((after.len(), after[0].label.as_str()), (1, "new@x.io"));
    assert_eq!(after[0].handle, before[0].handle, "what points at it still does");
}

#[test]
fn an_account_kept_before_it_had_a_key_is_found_by_its_name() {
    let (providers, _) = rig();
    providers.connect(DEVICE, &device("one", "a@x.io", None));
    assert_eq!(device_accounts(providers.connect(DEVICE, &device("two", "a@x.io", Some("u-1")))).len(), 1);
    assert_eq!(device_accounts(providers.connect(DEVICE, &device("three", "a@x.io", Some("u-2")))).len(), 2);
}

fn order(providers: &ModelProviders) -> Vec<String> {
    let keys = providers.keys(KEYED).expect("keys");
    keys.into_iter()
        .map(|(_, key)| {
            let config = Config::parse(agent_engine::providers::get(KEYED).expect("known"), key.secret());
            config.expect("config").api_key
        })
        .collect()
}

#[test]
fn without_a_balance_a_run_gets_only_the_account_in_use() {
    let (providers, _) = rig();
    providers.connect(KEYED, FIRST);
    providers.connect(KEYED, SECOND);
    assert_eq!(order(&providers), [SECOND]);
}

#[test]
fn without_an_email_the_token_s_subject_keeps_two_accounts_apart() {
    let (providers, _) = rig();
    let raw = |subject: &str| {
        format!(
            r#"{{"access_token":"a","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z","subject":"{subject}"}}"#
        )
    };
    let provider = ModelProvider::new("device-sub");
    providers.connect(provider, &raw("0f3a9c1e-user-one"));
    providers.connect(provider, &raw("7b22d410-user-two"));
    let event = providers.connect(provider, &raw("0f3a9c1e-user-one"));
    let Reply::Providers(ProviderEvent::Listed { providers: listed }) = event else { panic!("listed") };
    let summary = listed.into_iter().find(|p| p.provider == provider).expect("device-sub");
    let labels: Vec<String> = summary.accounts.into_iter().map(|a| a.label).collect();
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(labels[0].ends_with("0f3a9c1e") && labels[1].ends_with("7b22d410"), "{labels:?}");
}

#[test]
fn a_sign_in_that_names_no_one_is_added_as_a_numbered_account_and_never_replaces_one() {
    let (providers, _) = rig();
    let raw = r#"{"access_token":"a","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z"}"#;
    let provider = ModelProvider::new("device-sub");
    providers.connect(provider, raw);
    let event = providers.connect(provider, raw);
    let Reply::Providers(ProviderEvent::Listed { providers: listed }) = event else { panic!("listed") };
    let summary = listed.into_iter().find(|p| p.provider == provider).expect("device-sub");
    let labels: Vec<String> = summary.accounts.into_iter().map(|a| a.label).collect();
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(labels[1].ends_with("#2"), "{labels:?}");
}
