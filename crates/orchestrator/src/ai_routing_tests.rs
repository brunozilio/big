use domain::routing_rules::{AiRule, Condition, RoutingBook, validate};
use domain::tenancy::TeamRole;
use domain::workflow::WorkflowEvent;
use serde_json::json;

use super::*;

const EXTRA: &str = r#"export const fields = [
  { key: "who", fact: "person", values: "people", label: { en: "Who", es: "Quién", pt: "Quem" } },
  { key: "squad", fact: "teams", values: "teams" },
  { key: "level", fact: "input.level", values: ["low", { id: "high", label: { en: "High", es: "Alta", pt: "Alta" } }] },
  { key: "zone", fact: "application.name", values: ["Shop"] },
  { key: "helper", fact: "agent", values: "agents" },
];
"#;

fn seen(store: &Store, owner: &str) -> Facts {
    facts(store, Run { owner: Some(owner), role: Some("small"), provider: Some("p"), ..Run::default() })
}

fn catalog(store: &Store) -> Catalog<'_> {
    Catalog { store, workflows: vec!["flow".into()], language: Language::English, now: 0 }
}

#[test]
fn a_run_is_described_by_the_shipped_fields() {
    let store = Store::in_memory(100).expect("store");
    let ana = UserId("ana".into());
    store.create_team("a", "A").expect("team");
    store.create_team("b", "B").expect("team");
    store.set_member("b", &ana, TeamRole::Member).expect("member");
    let facts = seen(&store, "ana");
    assert_eq!(facts.of("person"), ["ana"]);
    assert_eq!(facts.of("team"), ["b"]);
    assert_eq!((facts.of(ROLE), facts.of("provider")), (&["small".to_owned()][..], &["p".to_owned()][..]));
    assert!(facts.of("application").is_empty() && facts.of("workflow").is_empty() && facts.of("agent").is_empty());
    let team = seen(&store, "team:a");
    assert_eq!((team.of("person").len(), team.of("team")), (0, &["a".to_owned()][..]));
    assert!(seen(&store, "org").of("team").is_empty());
}

#[test]
fn the_shipped_content_declares_each_field_over_a_platform_fact_and_list() {
    let fields = declared();
    let keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
    assert_eq!(keys, ["person", "team", "role", "application", "workflow", "provider", "agent"]);
    assert_eq!(reading(&fields, ROLE), ["role"]);
    for field in &fields {
        assert!(FACTS.contains(&field.fact.as_str()), "{}", field.fact);
        assert!(matches!(&field.values, ValuesFrom::List(name) if LISTS.contains(&name.as_str())), "{}", field.key);
        for language in [Language::English, Language::Spanish, Language::Portuguese] {
            assert_ne!(field.label(language), field.key, "{} in {language:?}", field.key);
        }
    }
    let store = Store::in_memory(100).expect("store");
    let shown = listed(&catalog(&store), &fields).expect("listed");
    let agents = shown.iter().find(|field| field.key == "agent").expect("agent");
    assert!(!agents.values.is_empty() && agents.values.iter().all(|value| !value.id.is_empty()), "{agents:?}");
}

fn extra() -> (tempfile::TempDir, Vec<FieldSpec>) {
    let folder = tempfile::tempdir().expect("folder");
    std::fs::write(folder.path().join(FILE), EXTRA).expect("declaration");
    let fields = declared_in(Some(folder.path()));
    (folder, fields)
}

fn item(store: &Store, input: serde_json::Value) {
    let created =
        WorkflowEvent::ItemCreated { id: ItemId::from("item-1"), workflow: "flow".into(), parent: None, input };
    store.append(&ItemId::from("item-1"), &[created]).expect("item");
}

#[test]
fn a_field_declared_by_content_over_a_platform_fact_routes_and_validates() {
    let (_folder, fields) = extra();
    assert_eq!(fields.len(), 5);
    let store = Store::in_memory(100).expect("store");
    let shop = store::Application { id: "app-1".into(), name: "Shop".into(), ..store::Application::default() };
    store.save_application(&shop).expect("application");
    item(&store, json!({ "level": "high", "application": { "id": "app-1" } }));
    let run = Run { item: Some("item-1"), agent: Some("explore"), ..Run::default() };
    let facts = facts_by(&store, run, &fields);
    assert_eq!((facts.of("level"), facts.of("zone")), (&["high".to_owned()][..], &["Shop".to_owned()][..]));
    assert_eq!(facts.of("helper"), ["explore"]);
    let rule = |id: &str, field: &str, value: &str| AiRule {
        id: id.into(),
        when: vec![Condition::new(field, &[value])],
        uses: vec!["p:1".into()],
        ..AiRule::default()
    };
    assert!(rule("a", "level", "high").matches(&facts) && !rule("b", "level", "low").matches(&facts));
    let known = known_by(&catalog(&store), vec!["p:1".into()], &fields).expect("known");
    let book = |rules: Vec<AiRule>| RoutingBook { rules, ..RoutingBook::default() };
    assert!(validate(&book(vec![rule("a", "level", "high"), rule("b", "zone", "Shop")]), &known).is_ok());
    assert!(validate(&book(vec![rule("a", "level", "mid")]), &known).is_err());
    assert!(validate(&book(vec![rule("a", "team", "a")]), &known).is_err(), "only declared fields are known");
    let shown = listed(&Catalog { language: Language::Portuguese, ..catalog(&store) }, &fields).expect("listed");
    assert_eq!((shown[0].label.as_str(), shown[1].label.as_str()), ("Quem", "squad"));
    assert_eq!(shown[2].values, [choice("low", "low"), choice("high", "Alta")]);
}

#[test]
fn a_path_fact_reads_scalars_and_lists_and_ignores_what_is_missing() {
    let value = json!({ "a": { "b": ["x", 2, true, ["deep"], { "c": 1 }] }, "n": null });
    assert_eq!(at(&value, "a.b"), ["x", "2", "true"]);
    assert_eq!(at(&value, "a.b.0"), ["x"]);
    assert!(at(&value, "a.missing").is_empty() && at(&value, "n").is_empty() && at(&value, "a").is_empty());
}
