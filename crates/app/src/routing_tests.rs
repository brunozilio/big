use std::sync::Arc;

use domain::routing_rules::{AiRule, Facts, RoutingBook, Run};
use domain::{ModelOption, ModelProvider, PromptRequest};

use super::*;
use crate::providers::InMemoryProviderStore;
use crate::secrets::InMemorySecretStore;

const KEYED: ModelProvider = ModelProvider::new("keyed");
const KEYED_TOO: ModelProvider = ModelProvider::new("keyed-too");
const ROLE: &str = "role";

struct Fixed(RoutingBook);

impl crate::AiRouting for Fixed {
    fn book(&self) -> RoutingBook {
        self.0.clone()
    }

    fn facts(&self, run: Run<'_>) -> Facts {
        let mut facts = Facts::default().with("team", &["a"]);
        facts.set("person", run.owner.map(str::to_owned).into_iter().collect());
        facts.set(ROLE, run.role.map(str::to_owned).into_iter().collect());
        facts
    }

    fn role_fields(&self) -> Vec<String> {
        vec![ROLE.to_owned()]
    }
}

fn rules(rules: Vec<AiRule>) -> Arc<Fixed> {
    Arc::new(Fixed(RoutingBook { rules, ..RoutingBook::default() }))
}

fn rig() -> (ModelProviders, String, String, String) {
    llm_providers::testing::install();
    let providers =
        ModelProviders::new(Arc::new(InMemoryProviderStore::default()), Arc::new(InMemorySecretStore::default()));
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
    assert_eq!(credentials.model_accounts, ["…bbbb", "…aaaa"], "the rule's order");
    assert_eq!(credentials.model_rule.as_deref(), Some("team"));
    assert_eq!(request.session.roles.get("small"), Some("keyed-too:mini"));
    let pinned = &credentials.pinned[0];
    assert_eq!((pinned.model.as_str(), pinned.provider), ("keyed-too:mini", KEYED_TOO));
    assert_eq!(pinned.accounts.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["…cccc"]);
}

#[test]
fn a_rule_with_no_usable_account_refuses_the_run_and_says_why() {
    let (providers, _, _, other) = rig();
    let only = rule(&format!(r#"{{"id":"x","name":"Elsewhere","use":[{{"account":"{other}"}}]}}"#));
    crate::install_ai_routing(rules(vec![only]));
    let mut request = run("bia");
    assert_eq!(apply(&providers, &mut request), Applied::All);
    assert!(request.host.credentials.model.is_none());
    let said = request.host.credentials.model_refusal.clone().unwrap_or_default();
    assert!(said.contains("Elsewhere") && said.contains("cccc"), "{said}");
}

#[test]
fn without_rules_the_run_is_left_as_before() {
    let (providers, ..) = rig();
    crate::install_ai_routing(rules(Vec::new()));
    let mut request = run("ana");
    assert_eq!(apply(&providers, &mut request), Applied::Nothing);
    assert!(request.host.credentials.model.is_none() && request.host.credentials.pinned.is_empty());
}
