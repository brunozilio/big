use domain::routing_rules::{AiRule, Condition, RoutingBook, Use, ValuesFrom, validate};
use domain::tenancy::GroupRole;
use domain::workflow::WorkflowEvent;
use serde_json::json;

use super::*;

const EXTRA: &str = r#"export const fields = [
  { key: "who", fact: "person.id", values: "people", label: { en: "Who", es: "Quién", pt: "Quem" } },
  { key: "squad", fact: ["person.groups", "group"], values: "groups" },
  { key: "home", fact: "application.group", values: "groups" },
  { key: "level", fact: ["input.level", "input.fallback"], values: ["low", { id: "high", label: { en: "High", es: "Alta", pt: "Alta" } }] },
  { key: "zone", fact: "application.name", values: { from: "applications", label: "label" } },
  { key: "helper", fact: "agent", values: "agents" },
  { key: "tier", fact: "role", values: "tiers" },
];
"#;

fn seen(store: &Store, owner: &str) -> Facts {
    facts(store, Run { owner: Some(owner), role: Some("small"), provider: Some("p"), ..Run::default() })
}

fn catalog(store: &Store) -> Catalog<'_> {
    Catalog { store, data: Path::new("/nowhere"), workflows: vec!["flow".into()], language: Language::English }
}

fn choice(id: &str, label: &str) -> Choice {
    Choice::new(id, label)
}

#[test]
fn a_run_is_described_by_the_shipped_fields() {
    let store = Store::in_memory(100).expect("store");
    let ana = UserId("ana".into());
    store.create_group("a", "A").expect("group");
    store.create_group("b", "B").expect("group");
    store.set_member("b", &ana, GroupRole::Member).expect("member");
    let facts = seen(&store, "ana");
    assert_eq!(facts.of("person"), ["ana"]);
    assert_eq!(facts.of("group"), ["b"]);
    assert_eq!((facts.of("role"), facts.of("provider")), (&["small".to_owned()][..], &["p".to_owned()][..]));
    assert!(facts.of("application").is_empty() && facts.of("workflow").is_empty() && facts.of("agent").is_empty());
    let group = seen(&store, "group:a");
    assert_eq!((group.of("person").len(), group.of("group")), (0, &["a".to_owned()][..]));
    assert!(seen(&store, "org").of("group").is_empty());
}

#[test]
fn the_run_document_carries_the_person_the_application_and_its_owner_group_apart() {
    let store = Store::in_memory(100).expect("store");
    store.create_group("own", "Own").expect("group");
    store.set_member("own", &UserId("ana".into()), GroupRole::Member).expect("member");
    store.create_group("home", "Home").expect("group");
    let shop = store::Application { id: "app-1".into(), name: "Shop".into(), ..store::Application::default() };
    store.save_application(&shop).expect("application");
    store.set_owner(APPLICATION, "app-1", "group:home").expect("owner");
    item(&store, json!({ "application": { "id": "app-1" } }));
    let run = Run { owner: Some("ana"), item: Some("item-1"), role: Some("main"), ..Run::default() };
    let shown = document(&store, run);
    assert_eq!(shown["application"]["id"], "app-1");
    assert_eq!((&shown["application"]["name"], &shown["application"]["group"]), (&json!("Shop"), &json!("home")));
    assert_eq!(shown["workflow"], "flow");
    let fields = declared();
    let facts = routing_rules::facts_of(&shown, &fields);
    assert_eq!(facts.of("application"), ["app-1"]);
    assert!(facts.of("group").contains(&"home".to_owned()), "the shipped group field also reads the application's group");
}

#[test]
fn the_shipped_content_declares_each_field_over_the_run_and_the_catalog() {
    let fields = declared();
    let keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
    assert_eq!(keys, ["person", "group", "role", "purpose", "application", "workflow", "provider", "agent"]);
    assert_eq!((role_fields(&fields), purpose_fields(&fields)), (vec!["role".to_owned()], vec!["purpose".to_owned()]));
    let group = fields.iter().find(|field| field.key == "group").expect("group");
    assert_eq!(group.facts, ["person.groups", "group", "application.group"]);
    let store = Store::in_memory(100).expect("store");
    let shipped = catalog_document(&catalog(&store)).expect("catalog");
    for field in &fields {
        let ValuesFrom::Catalog { path, .. } = &field.values else { panic!("{} lists from the catalog", field.key) };
        assert!(shipped.get(path).is_some_and(serde_json::Value::is_array), "{path}");
        for language in [Language::English, Language::Spanish, Language::Portuguese] {
            assert_ne!(field.label(language), field.key, "{} in {language:?}", field.key);
        }
    }
    let shown = listed(&catalog(&store), &fields).expect("listed");
    let agents = shown.iter().find(|field| field.key == "agent").expect("agent");
    assert!(!agents.values.is_empty() && agents.values.iter().all(|value| !value.id.is_empty()), "{agents:?}");
}

fn extra() -> (tempfile::TempDir, Vec<FieldSpec>) {
    let folder = tempfile::tempdir().expect("folder");
    let file = folder.path().join(FILE);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    std::fs::write(file, EXTRA).expect("declaration");
    let fields = declared_in(Some(folder.path()));
    (folder, fields)
}

fn item(store: &Store, input: serde_json::Value) {
    let created =
        WorkflowEvent::ItemCreated { id: ItemId::from("item-1"), workflow: "flow".into(), parent: None, input };
    store.append(&ItemId::from("item-1"), &[created]).expect("item");
}

#[test]
fn a_field_declared_by_content_over_any_path_of_the_run_routes_and_validates() {
    let (_folder, fields) = extra();
    assert_eq!(fields.len(), 7);
    let store = Store::in_memory(100).expect("store");
    let shop = store::Application { id: "app-1".into(), name: "Shop".into(), ..store::Application::default() };
    store.save_application(&shop).expect("application");
    store.create_group("home", "Home").expect("group");
    store.set_owner(APPLICATION, "app-1", "group:home").expect("owner");
    item(&store, json!({ "level": "high", "fallback": "low", "application": { "id": "app-1" } }));
    let run = Run { item: Some("item-1"), agent: Some("explore"), ..Run::default() };
    let facts = facts_by(&store, run, &fields);
    assert_eq!(facts.of("level"), ["high", "low"], "the values of every path are joined");
    assert_eq!((facts.of("zone"), facts.of("home")), (&["Shop".to_owned()][..], &["home".to_owned()][..]));
    assert!(facts.of("squad").is_empty(), "the owner's groups are apart from the application's");
    assert_eq!(facts.of("helper"), ["explore"]);
    let rule = |id: &str, field: &str, value: &str| AiRule {
        id: id.into(),
        when: vec![Condition::new(field, &[value])],
        uses: vec![Use::account("a1")],
        ..AiRule::default()
    };
    assert!(rule("a", "level", "high").matches(&facts) && !rule("b", "level", "mid").matches(&facts));
    let known = known_by(&catalog(&store), vec!["a1".into()], &fields).expect("known");
    let book = |rules: Vec<AiRule>| RoutingBook { rules, ..RoutingBook::default() };
    assert!(validate(&book(vec![rule("a", "level", "high"), rule("b", "zone", "app-1")]), &known).is_ok());
    assert!(validate(&book(vec![rule("a", "level", "mid")]), &known).is_err());
    assert!(validate(&book(vec![rule("a", "group", "a")]), &known).is_err(), "only declared fields are known");
    let shown = listed(&Catalog { language: Language::Portuguese, ..catalog(&store) }, &fields).expect("listed");
    assert_eq!((shown[0].label.as_str(), shown[1].label.as_str()), ("Quem", "squad"));
    assert_eq!(shown[3].values, [choice("low", "low"), choice("high", "Alta")]);
    assert_eq!(shown[4].values, [choice("app-1", "Shop")]);
    assert_eq!(role_fields(&fields), ["tier"]);
}

#[test]
fn old_rules_land_on_the_fields_that_read_the_person_the_groups_and_the_role() {
    let (_folder, fields) = extra();
    let found = upgrade(&fields, vec![("p:1".into(), "a1".into())]);
    assert_eq!((found.person.as_str(), found.group.as_str(), found.role.as_str()), ("who", "squad", "tier"));
    assert_eq!(found.former, [("p:1".to_owned(), "a1".to_owned())]);
    let none = upgrade(&[], Vec::new());
    assert_eq!(none, Upgrade::default(), "with no field declared the old names are kept");
}

#[test]
fn the_agents_list_has_the_project_agents_and_the_shipped_ones() {
    let project = tempfile::tempdir().expect("project");
    let folder = project.path().join(concat!(brand::dir!(), "/agents"));
    std::fs::create_dir_all(&folder).expect("agents folder");
    let agent = "---\nname: house-helper\ndescription: Helps the house.\n---\nHelp.\n";
    std::fs::write(folder.join("house-helper.md"), agent).expect("agent");
    let listed = agents_in(&[project.path().to_path_buf()]);
    let names: Vec<&str> = listed.as_array().into_iter().flatten().filter_map(|agent| agent["id"].as_str()).collect();
    assert_eq!(names.first(), Some(&"house-helper"), "{names:?}");
    let shipped = agents_in(&[]);
    assert!(shipped.as_array().is_some_and(|all| all.len() + 1 == names.len()), "{names:?}");
}
