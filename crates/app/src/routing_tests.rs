use std::sync::Arc;

use domain::provider::ProviderKey;
use domain::routing_rules::{AiRule, Facts, RoutingBook, Run};
use domain::{ModelOption, ModelProvider, PromptRequest};

use super::*;
use crate::providers::{InMemoryProviderStore, ModelCatalog};
use crate::secrets::InMemorySecretStore;

const KEYED: ModelProvider = ModelProvider::new("keyed");
const KEYED_TOO: ModelProvider = ModelProvider::new("keyed-too");
const ROLE: &str = "role";
const PURPOSE: &str = "purpose";

struct Fixed(RoutingBook);

impl crate::AiRouting for Fixed {
    fn book(&self) -> RoutingBook {
        self.0.clone()
    }

    fn facts(&self, run: Run<'_>) -> Facts {
        let mut facts = Facts::default().with("team", &["a"]);
        facts.set("person", run.owner.map(str::to_owned).into_iter().collect());
        facts.set(ROLE, run.role.map(str::to_owned).into_iter().collect());
        facts.set(PURPOSE, run.purpose.map(str::to_owned).into_iter().collect());
        facts
    }

    fn role_fields(&self) -> Vec<String> {
        vec![ROLE.to_owned()]
    }

    fn purpose_fields(&self) -> Vec<String> {
        vec![PURPOSE.to_owned()]
    }
}

struct Listed;

impl ModelCatalog for Listed {
    fn models(&self, provider: ModelProvider, _key: ProviderKey) -> Result<Vec<ModelOption>, String> {
        let big = ModelOption::new(format!("{}:big-too", provider.id()), "Big Too").served_by(provider);
        Ok(vec![big.with_window(4242)])
    }
}

fn rules(rules: Vec<AiRule>) -> Arc<Fixed> {
    Arc::new(Fixed(RoutingBook { rules, ..RoutingBook::default() }))
}

fn rig() -> (ModelProviders, String, String, String) {
    llm_providers::testing::install();
    let providers =
        ModelProviders::new(Arc::new(InMemoryProviderStore::default()), Arc::new(InMemorySecretStore::default()))
            .with_catalog(Arc::new(Listed));
    providers.connect(KEYED, "sk-key-0123456789aaaa");
    providers.connect(KEYED, "sk-key-0123456789bbbb");
    providers.connect(KEYED_TOO, "sk-key-0123456789cccc");
    let refs: Vec<String> = providers.routing_accounts().into_iter().map(|account| account.id).collect();
    (providers, refs[0].clone(), refs[1].clone(), refs[2].clone())
}

fn rule(text: &str) -> AiRule {
    serde_json::from_str(text).expect("rule")
}

fn run(owner: &str) -> PromptRequest {
    let mut request = PromptRequest::plain("/repo".into(), "hi", ModelOption::new("m", "M").served_by(KEYED));
    request.host.owner = Some(owner.to_owned());
    request
}

fn pooled(accounts: &[domain::credentials::PoolAccount]) -> Vec<(&str, &str, &str)> {
    accounts
        .iter()
        .map(|account| (account.label.as_str(), account.model.id.as_str(), account.rule.as_deref().unwrap_or_default()))
        .collect()
}

#[test]
fn rules_route_the_session_and_a_role_to_their_own_accounts() {
    let (providers, first, second, other) = rig();
    let team = rule(&format!(
        r#"{{"id":"team","name":"Team","when":[{{"field":"team","values":["a"]}}],"use":[{{"account":"{second}"}},{{"account":"{first}"}}]}}"#
    ));
    let small = rule(&format!(
        r#"{{"id":"small","when":[{{"field":"person","values":["ana"]}},{{"field":"role","values":["small"]}}],"use":[{{"account":"{other}"}}],"model":"keyed-too:mini"}}"#
    ));
    crate::install_ai_routing(rules(vec![small, team]));
    let mut request = run("ana");
    assert_eq!(apply(&providers, &mut request), Applied::All);
    let credentials = &request.host.credentials;
    assert_eq!(pooled(&credentials.model_pool), [("…bbbb", "m", "team"), ("…aaaa", "m", "team")], "the rule's order");
    assert_eq!(credentials.model_rule.as_deref(), Some("team"));
    assert_eq!(request.session.roles.get("small"), Some("keyed-too:mini"));
    let pinned = &credentials.pinned[0];
    assert_eq!((pinned.model.as_str(), pinned.provider), ("keyed-too:mini", KEYED_TOO));
    let recourse = [("…cccc", "keyed-too:mini", "small"), ("…bbbb", "m", "team"), ("…aaaa", "m", "team")];
    assert_eq!(pooled(&pinned.accounts), recourse, "the rules below stay as the recourse");
}

#[test]
fn a_later_rule_s_account_on_another_provider_joins_the_pool_with_the_model_it_must_use() {
    let (providers, first, _, other) = rig();
    let near = rule(&format!(r#"{{"id":"near","use":[{{"account":"{first}"}}]}}"#));
    let far = rule(&format!(r#"{{"id":"far","use":[{{"account":"{other}"}}]}}"#));
    crate::install_ai_routing(rules(vec![near, far]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    let pool = &request.host.credentials.model_pool;
    assert_eq!(pooled(pool), [("…aaaa", "m", "near"), ("…cccc", "keyed-too:big-too", "far")]);
    assert_eq!(pool[1].model.provider, KEYED_TOO, "the provider's declared model for the session's tier");
    assert_eq!(pool[1].model.window, Some(4242), "described from the provider's catalog");
    assert_eq!(request.session.model.id, "m", "the run starts on the first rule's account");
}

#[test]
fn a_rule_s_own_model_on_another_provider_is_looked_up_in_that_provider_s_catalog() {
    let (providers, _, _, other) = rig();
    let far = rule(&format!(r#"{{"id":"far","use":[{{"account":"{other}"}}],"model":"keyed-too:big-too"}}"#));
    crate::install_ai_routing(rules(vec![far]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    let model = &request.session.model;
    assert_eq!((model.id.as_str(), model.provider, model.window), ("keyed-too:big-too", KEYED_TOO, Some(4242)));
    assert_eq!(model.label, "Big Too");
}

#[test]
fn a_role_rule_without_a_model_uses_its_accounts_with_the_tier_s_declared_model() {
    let (providers, first, _, other) = rig();
    let team = rule(&format!(r#"{{"id":"team","use":[{{"account":"{first}"}}]}}"#));
    let small = rule(&format!(
        r#"{{"id":"cheap","when":[{{"field":"role","values":["small"]}}],"use":[{{"account":"{other}"}}]}}"#
    ));
    crate::install_ai_routing(rules(vec![small, team]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    assert_eq!(request.session.roles.get("small"), Some("keyed-too:mini-too"));
    let pinned = request.host.credentials.pinned.iter().find(|pinned| pinned.model == "keyed-too:mini-too");
    let pinned = pinned.expect("the small role is pinned to its rule's accounts");
    let pool = pooled(&pinned.accounts);
    assert_eq!(
        pool,
        [("…cccc", "keyed-too:mini-too", "cheap"), ("…aaaa", "m", "team")],
        "the rule below is the recourse"
    );
    assert_eq!(pinned.provider, KEYED_TOO);
}

#[test]
fn a_role_rule_on_a_provider_that_takes_tiers_from_the_account_s_catalog_uses_its_first_model() {
    let (providers, first, _, _) = rig();
    let listed = ModelProvider::new("browser-sub");
    providers.connect(
        listed,
        r#"{"access_token":"a","refresh_token":"r","expires_at":"2099-01-01T00:00:00Z","email":"l@x.io"}"#,
    );
    let own = providers.routing_accounts().into_iter().find(|account| account.provider == listed).expect("connected");
    let team = rule(&format!(r#"{{"id":"team","use":[{{"account":"{first}"}}]}}"#));
    let local = format!(
        r#"{{"id":"local","when":[{{"field":"role","values":["explore"]}}],"use":[{{"account":"{}"}}]}}"#,
        own.id
    );
    crate::install_ai_routing(rules(vec![rule(&local), team]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    assert_eq!(request.session.roles.get("explore"), Some("browser-sub:big-too"), "the first model the account lists");
    let pinned = request.host.credentials.pinned.iter().find(|pinned| pinned.model == "browser-sub:big-too");
    let pinned = pinned.expect("the role is pinned to the account");
    assert_eq!((pinned.provider, pinned.accounts[0].label.as_str()), (listed, "l@x.io"));
}

#[test]
fn calls_on_another_provider_carry_the_rule_that_chose_its_account() {
    let (providers, first, _, other) = rig();
    let team = rule(&format!(r#"{{"id":"team","use":[{{"account":"{first}"}},{{"account":"{other}"}}]}}"#));
    crate::install_ai_routing(rules(vec![team]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    let others = &request.host.credentials.other_models;
    let far = others.iter().find(|other| other.provider == KEYED_TOO).expect("the other provider");
    assert_eq!(far.rule.as_deref(), Some("team"));
}

#[test]
fn a_rule_with_no_usable_account_refuses_the_run_and_says_why() {
    let (providers, first, ..) = rig();
    let only = rule(&format!(r#"{{"id":"x","name":"Elsewhere","use":[{{"account":"{first}"}}]}}"#));
    crate::install_ai_routing(rules(vec![only]));
    let mut request = run("bia");
    request.session.model = ModelOption::new("x", "X").served_by(KEYED_TOO);
    assert_eq!(apply(&providers, &mut request), Applied::All);
    assert!(request.host.credentials.model.is_none());
    let said = request.host.credentials.model_refusal.clone().unwrap_or_default();
    assert!(said.contains("Elsewhere") && said.contains("aaaa"), "{said}");
}

#[test]
fn without_rules_the_run_is_left_as_before() {
    let (providers, ..) = rig();
    crate::install_ai_routing(rules(Vec::new()));
    let mut request = run("ana");
    assert_eq!(apply(&providers, &mut request), Applied::Nothing);
    assert!(request.host.credentials.model.is_none() && request.host.credentials.pinned.is_empty());
}

#[test]
fn a_renamed_tier_and_an_added_one_are_routed_by_their_own_names() {
    let folder = tempfile::tempdir().expect("folder");
    let tiers = r#"export const tiers = [{ name: "work", aliases: ["main"], session: true },
      { name: "chores", aliases: ["small"], purposes: ["background"] }, { name: "extra", fallback: "chores" }];"#;
    let file = folder.path().join(agent_engine::tiers::FILE);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    std::fs::write(file, tiers).expect("tiers");
    assert_eq!(agent_engine::tiers::read_from(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    let (providers, first, _, other) = rig();
    let team = rule(&format!(r#"{{"id":"team","use":[{{"account":"{first}"}},{{"account":"{other}"}}]}}"#));
    let role = |id: &str, model: &str| {
        rule(&format!(
            r#"{{"id":"{id}","when":[{{"field":"role","values":["{id}"]}}],"use":[{{"account":"{other}"}}]{model}}}"#
        ))
    };
    let rules_of = vec![role("chores", ""), role("extra", r#","model":"keyed-too:extra""#), team];
    crate::install_ai_routing(rules(rules_of));
    let mut request = run("ana");
    request.session.roles.set("small", Some("keyed-too:stored".into()));
    apply(&providers, &mut request);
    let roles: Vec<(&str, &str)> = request.session.roles.iter().collect();
    assert_eq!(roles, [("chores", "keyed-too:stored"), ("extra", "keyed-too:extra")]);
    let pool = pooled(&request.host.credentials.model_pool);
    assert_eq!(pool[1], ("…cccc", "keyed-too:big-too", "team"), "the old name's model serves the renamed session tier");
    let mut fresh = run("ana");
    apply(&providers, &mut fresh);
    assert_eq!(fresh.session.roles.get("chores"), Some("keyed-too:mini-too"));
}

#[test]
fn a_rule_on_one_purpose_routes_only_that_background_work() {
    let (providers, first, _, other) = rig();
    let titles = rule(&format!(
        r#"{{"id":"titles","when":[{{"field":"purpose","values":["title"]}}],"use":[{{"account":"{other}"}}],"model":"keyed-too:mini"}}"#
    ));
    let recaps = rule(&format!(
        r#"{{"id":"recaps","when":[{{"field":"purpose","values":["recap"]}}],"use":[{{"account":"{other}"}}]}}"#
    ));
    let team = rule(&format!(r#"{{"id":"team","use":[{{"account":"{first}"}}]}}"#));
    crate::install_ai_routing(rules(vec![titles, recaps, team]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    let roles: Vec<(&str, &str)> = request.session.roles.iter().collect();
    assert_eq!(roles, [("purpose:recap", "keyed-too:mini-too"), ("purpose:title", "keyed-too:mini")]);
    assert_eq!(pooled(&request.host.credentials.model_pool)[0], ("…aaaa", "m", "team"), "the session keeps its rule");
    let pinned = request.host.credentials.pinned.iter().find(|pinned| pinned.model == "keyed-too:mini").expect("pinned");
    assert_eq!(pooled(&pinned.accounts)[0], ("…cccc", "keyed-too:mini", "titles"));
}

#[test]
fn a_purpose_rule_that_lands_on_the_session_s_model_pins_nothing_over_the_session() {
    let (providers, first, second, _) = rig();
    let titles = rule(&format!(
        r#"{{"id":"titles","when":[{{"field":"purpose","values":["title"]}}],"use":[{{"account":"{second}"}}],"model":"m"}}"#
    ));
    let team = rule(&format!(r#"{{"id":"team","use":[{{"account":"{first}"}}]}}"#));
    crate::install_ai_routing(rules(vec![titles, team]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    assert_eq!(request.session.roles.iter().collect::<Vec<_>>(), [("purpose:title", "m")]);
    assert!(request.host.credentials.pinned.is_empty());
}

fn stuck_rule(account: &str, model: &str) -> AiRule {
    rule(&format!(
        r#"{{"id":"stuck","when":[{{"field":"purpose","values":["stuck"]}}],"use":[{{"account":"{account}"}}],"model":"{model}"}}"#
    ))
}

#[test]
fn a_rule_for_a_stuck_agent_names_the_model_and_keeps_only_its_own_accounts() {
    let (providers, first, _, other) = rig();
    let small = rule(&format!(
        r#"{{"id":"small","when":[{{"field":"role","values":["small"]}}],"use":[{{"account":"{other}"}}],"model":"keyed-too:mini"}}"#
    ));
    let team = rule(&format!(r#"{{"id":"team","use":[{{"account":"{first}"}}]}}"#));
    crate::install_ai_routing(rules(vec![small.clone(), team.clone()]));
    let mut without = run("ana");
    apply(&providers, &mut without);
    assert_eq!(without.session.roles.get("purpose:stuck"), None, "the small model is not where a stuck agent goes");
    crate::install_ai_routing(rules(vec![small, stuck_rule(&other, "keyed-too:strong"), team]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    assert_eq!(request.session.roles.get("purpose:stuck"), Some("keyed-too:strong"));
    let pinned = request.host.credentials.pinned.iter().find(|pinned| pinned.model == "keyed-too:strong").expect("pinned");
    assert_eq!(pooled(&pinned.accounts), [("…cccc", "keyed-too:strong", "stuck")]);
}

#[test]
fn a_stuck_agent_is_not_moved_to_a_model_another_rule_holds_on_other_accounts() {
    let (providers, first, second, _) = rig();
    let small = rule(&format!(
        r#"{{"id":"small","when":[{{"field":"role","values":["small"]}}],"use":[{{"account":"{first}"}}],"model":"strong"}}"#
    ));
    let team = rule(&format!(r#"{{"id":"team","use":[{{"account":"{first}"}}]}}"#));
    crate::install_ai_routing(rules(vec![small, stuck_rule(&second, "strong"), team]));
    let mut request = run("ana");
    apply(&providers, &mut request);
    assert_eq!(request.session.roles.get("small"), Some("strong"));
    assert_eq!(request.session.roles.get("purpose:stuck"), None);
}
