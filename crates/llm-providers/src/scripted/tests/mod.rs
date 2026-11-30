mod configured;
mod machine;
mod ownership;
mod prices;

use crate::Provider;
use crate::scripted::ScriptedProvider;
use serde_json::json;

fn fixture(name: &str, files: &[(&str, &str)]) -> ScriptedProvider {
    let root = std::env::temp_dir().join(format!("fixture-{name}-{}", uuid::Uuid::new_v4()));
    for (path, text) in files {
        let file = root.join(format!("providers/{name}/{path}"));
        std::fs::create_dir_all(file.parent().unwrap_or(&root)).unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(file, text).unwrap_or_else(|error| panic!("{error}"));
    }
    let loaded = ScriptedProvider::load_in(Some(&root), &format!("providers/{name}/index.ts"));
    let _ = std::fs::remove_dir_all(&root);
    loaded.unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn installed(name: &str, files: &[(&str, &str)]) -> &'static dyn Provider {
    let leaked: &'static ScriptedProvider = Box::leak(Box::new(fixture(name, files)));
    crate::providers::install(&[leaked]);
    leaked
}

#[test]
fn a_provider_may_say_how_an_account_is_shown_and_otherwise_it_is_shown_as_kept() {
    let declared = r#"export function provider() { return { id: "named", name: "Named" }; }
export function accountName({ account }) {
  if (account === "broken") throw new Error("no");
  return account.startsWith("long:") ? account.slice(5) : account === "blank" ? " " : null;
}"#;
    let named = fixture("named", &[("index.ts", declared)]);
    let shown = |account: &str| named.account_name(account);
    assert_eq!(shown("long:short"), "short");
    for kept in ["a@x.io", "blank", "broken", ""] {
        assert_eq!(shown(kept), kept);
    }
    let silent = fixture("silent", &[("index.ts", r#"export function provider() { return { id: "silent", name: "S" }; }"#)]);
    assert_eq!(silent.account_name("long:short"), "long:short");
}

#[test]
fn a_provider_may_say_what_identifies_an_account() {
    let declared = r#"export function provider() { return { id: "identified", name: "I", access: "browser" }; }
export function accountKey({ config }) {
  if (config.auth?.subject === "broken") throw new Error("no");
  return config.auth?.subject ?? null;
}"#;
    let identified = fixture("identified", &[("index.ts", declared)]);
    let key = |provider: &ScriptedProvider, subject: Option<&str>| {
        let tokens = crate::oauth::Tokens { subject: subject.map(str::to_owned), ..crate::oauth::Tokens::bearer("a") };
        provider.account_key(&crate::Config { auth: Some(tokens), ..crate::Config::default() })
    };
    assert_eq!(key(&identified, Some(" u-1 ")).as_deref(), Some("u-1"));
    for none in [None, Some(" "), Some("broken")] {
        assert_eq!(key(&identified, none), None);
    }
    let silent = fixture("keyless", &[("index.ts", r#"export function provider() { return { id: "keyless", name: "K" }; }"#)]);
    assert_eq!(key(&silent, Some("u-1")), None);
}

#[test]
fn a_provider_declares_the_discount_of_its_low_priority_mode_and_none_is_the_default() {
    let root = std::env::temp_dir().join(format!("later-discount-{}", uuid::Uuid::new_v4()));
    let folder = root.join("providers/cheap");
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
    let declared = r#"export function provider() { return { id: "cheap", name: "Cheap", laterDiscount: 0.5 }; }"#;
    std::fs::write(folder.join("index.ts"), declared).unwrap_or_else(|error| panic!("{error}"));
    let loaded = crate::scripted::ScriptedProvider::load_in(Some(&root), "providers/cheap/index.ts");
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(loaded.unwrap_or_else(|error| panic!("{error}")).later_discount(), Some(0.5));
    let plain =
        fixture("plain", &[("index.ts", r#"export function provider() { return { id: "plain", name: "Plain" }; }"#)]);
    assert_eq!(plain.later_discount(), None);
}

#[test]
fn a_way_declares_its_own_usage_name_and_prices_and_a_provider_its_models_per_tier() {
    let root = std::env::temp_dir().join(format!("way-usage-{}", uuid::Uuid::new_v4()));
    let folder = root.join("providers/twoway");
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
    let declared = r#"export function provider() { return { id: "twoway", name: "Two Way", priceDate: "2026-01-01",
  prices: { "m-1": { input: 9, output: 9, cacheRead: 9, cacheWrite: 0, tiers: [] } },
  tierModels: { main: "m-1", Plan: "m-2" }, smallModel: "m-0", wayName: { en: "Plan", pt: "Plano" } }; }
export function ways() { return [{ key: "sub", holder: "person" },
  { key: "api_key", holder: "service", tierModels: { Small: "m-api-small" }, usage: { name: "Two Way API", priceDate: "2026-11-29",
    prices: { "m-1": { input: 1, output: 2, cacheRead: 0.5, cacheWrite: 0, tiers: [], search: 0.03 } } } }]; }"#;
    std::fs::write(folder.join("index.ts"), declared).unwrap_or_else(|error| panic!("{error}"));
    let loaded = crate::scripted::ScriptedProvider::load_in(Some(&root), "providers/twoway/index.ts");
    let _ = std::fs::remove_dir_all(&root);
    let loaded = loaded.unwrap_or_else(|error| panic!("{error}"));
    let cache = crate::model::Cache::default();
    let input =
        |way: &str| crate::priced_way(&loaded, way, "m-1", crate::Asked::today(0, cache)).map(|rates| rates.input);
    assert_eq!((input("api_key"), input("sub"), input("")), (Some(1_000_000), Some(9_000_000), Some(9_000_000)));
    assert_eq!(
        crate::priced_way(&loaded, "api_key", "m-9", crate::Asked::today(0, cache)),
        None,
        "the way's own table replaces the provider's"
    );
    let searched = |way: &str| crate::search_price(&loaded, way, "m-1", crate::today()).map(|price| price.micro);
    assert_eq!((searched("api_key"), searched("sub")), (Some(30_000), None), "a way's table can charge per search");
    assert_eq!(crate::ways::shown_name(&loaded, "api_key").as_deref(), Some("Two Way API"));
    assert_eq!(crate::ways::shown_name(&loaded, "sub"), None);
    assert_eq!(
        (crate::price_date(&loaded, "api_key"), crate::price_date(&loaded, "sub")),
        ("2026-11-29".into(), "2026-01-01".into())
    );
    assert_eq!(loaded.tier_model("background"), Some("m-0"), "the old field is the background model");
    let newer = r#"export function provider() { return { id: "newer", name: "Newer", smallModel: "old", tierModels: { Background: "new", title: "t" } }; }"#;
    let newer = fixture("newer", &[("index.ts", newer)]);
    let named = ["background", "title", "recap"].map(|tier| newer.tier_model(tier));
    assert_eq!(named, [Some("new"), Some("t"), None], "the new form wins over the old field");
    let tiers = ["main", "plan", "small", "explore"].map(|tier| loaded.tier_model(tier));
    assert_eq!(tiers, [Some("m-1"), Some("m-2"), None, None]);
    let listed = json!([{ "name": "main" }, { "name": "small", "purposes": ["background"] }]);
    let known = domain::model_roles::Tiers::read(&listed);
    let by_way = |way: &str, tier: &str| crate::ways::declared_tier(&loaded, way, &known, tier);
    assert_eq!(by_way("api_key", "small").as_deref(), Some("m-api-small"), "a way names its own model for a tier");
    assert_eq!(by_way("api_key", "main").as_deref(), Some("m-1"), "and keeps the provider's for the others");
    assert_eq!(by_way("sub", "small").as_deref(), Some("m-0"), "its small model serves the background tier");
    let listed = json!([{ "name": "work", "aliases": ["main"] }, { "name": "chores", "aliases": ["small"], "purposes": ["background"] },
        { "name": "extra" }]);
    let renamed = domain::model_roles::Tiers::read(&listed);
    let by_way = |way: &str, tier: &str| crate::ways::declared_tier(&loaded, way, &renamed, tier);
    assert_eq!(by_way("api_key", "chores").as_deref(), Some("m-api-small"), "a renamed tier keeps its model");
    assert_eq!((by_way("sub", "chores").as_deref(), by_way("", "work").as_deref()), (Some("m-0"), Some("m-1")));
    assert_eq!(by_way("sub", "extra"), None, "an added tier has only what is declared for it");
    let named = [domain::Language::English, domain::Language::Spanish, domain::Language::Portuguese]
        .map(|language| loaded.main_way_name(language));
    assert_eq!(named, [Some("Plan".into()), Some("Plan".into()), Some("Plano".into())], "the main way's short name");
}

#[test]
fn a_provider_or_one_of_its_ways_declares_that_tiers_come_from_the_account_s_catalog() {
    let declared = r#"export function provider() { return { id: "listed", name: "Listed", catalogTiers: true }; }
export function ways() { return [{ key: "local" }, { key: "fixed", catalogTiers: false, tierModels: { main: "m-1" } }]; }"#;
    let listed = fixture("listed", &[("index.ts", declared)]);
    let takes = |way: &str| crate::ways::catalog_tiers(&listed, way);
    assert_eq!((listed.catalog_tiers(), takes("local"), takes(""), takes("fixed")), (true, true, true, false));
    let plain =
        fixture("plain", &[("index.ts", r#"export function provider() { return { id: "plain", name: "Plain" }; }"#)]);
    assert!(!plain.catalog_tiers() && !crate::ways::catalog_tiers(&plain, ""), "off unless declared");
}

#[test]
fn a_provider_picks_each_tier_s_model_from_the_catalog_or_the_first_one_listed_serves() {
    let declared = r#"export function provider() { return { id: "picky", name: "Picky", catalogTiers: true, servesAll: true }; }
export function tierModel({ weight, way, models }) {
  if (weight === "light") return models.reduce((a, b) => (a.capabilities.size <= b.capabilities.size ? a : b)).id;
  if (way === "odd") return "not-listed";
  return null;
}"#;
    let picky = fixture("picky", &[("index.ts", declared)]);
    let sized = |id: &str, size: u64| {
        let mut model = domain::ModelOption::new(id, id);
        let mut capabilities = domain::model::ModelCapabilities::default();
        capabilities.declared.insert("size".into(), serde_json::json!(size));
        model.capabilities = Some(capabilities);
        model
    };
    let models = [domain::ModelOption::new(" ", ""), sized("big", 30), sized("tiny", 2), sized("mid", 9)];
    let pick = |tier: (&str, Option<&str>), way: &str| crate::ways::catalog_pick(&picky, way, tier, &models);
    assert_eq!(pick(("Chores", Some("light")), "").as_deref(), Some("tiny"));
    assert_eq!(pick(("main", None), "").as_deref(), Some("big"), "nothing picked takes the first listed");
    assert_eq!(pick(("main", None), "odd").as_deref(), Some("big"), "a model the catalog does not list is not taken");
    assert!(picky.serves_listed());
    let plain =
        fixture("plain", &[("index.ts", r#"export function provider() { return { id: "plain", name: "Plain" }; }"#)]);
    assert_eq!(crate::ways::catalog_pick(&plain, "", ("small", None), &models).as_deref(), Some("big"));
    assert!(!plain.serves_listed());
}

#[test]
fn a_provider_declares_where_and_how_it_keeps_data_and_a_model_may_say_otherwise() {
    let root = std::env::temp_dir().join(format!("handling-{}", uuid::Uuid::new_v4()));
    let folder = root.join("providers/regional");
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
    let declared = r#"export function provider() { return { id: "regional", name: "Regional", region: "us-east-1", dataHandling: { training: "no", retention: 30 } }; }
export function handling({ name }) { return name.startsWith("eu-") ? { region: "eu-west-1" } : null; }"#;
    std::fs::write(folder.join("index.ts"), declared).unwrap_or_else(|error| panic!("{error}"));
    let loaded = crate::scripted::ScriptedProvider::load_in(Some(&root), "providers/regional/index.ts");
    let _ = std::fs::remove_dir_all(&root);
    let loaded = loaded.unwrap_or_else(|error| panic!("{error}"));
    let us = domain::data_policy::Handling {
        region: Some("us-east-1".into()),
        training: Some(false),
        retention_days: Some(30),
    };
    assert_eq!(loaded.handling("m"), us);
    assert_eq!(loaded.handling("eu-m"), domain::data_policy::Handling { region: Some("eu-west-1".into()), ..us });
}

#[test]
fn a_provider_that_declares_no_region_or_retention_claims_none() {
    let plain =
        fixture("plain", &[("index.ts", r#"export function provider() { return { id: "plain", name: "Plain" }; }"#)]);
    assert_eq!(plain.handling("any"), domain::data_policy::Handling::default());
}

#[test]
fn a_provider_declares_who_holds_its_credential_and_the_ways_it_takes_a_pasted_one() {
    let root = std::env::temp_dir().join(format!("holder-{}", uuid::Uuid::new_v4()));
    let folder = root.join("providers/keyed");
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
    let declared = r#"
export function provider() { return { id: "keyed", name: "Keyed", access: "browser", holder: " service ", shared: true }; }
export const ways = ({ language }) => [{ key: "api_key", label: language }, { key: "paired", holder: "person", shared: true }];
export const connect = ({ method, fields }) => ({ api_key: `${method}:${fields.key}`, auth: { access_token: "t" } });
"#;
    std::fs::write(folder.join("index.ts"), declared).unwrap_or_else(|error| panic!("{error}"));
    let loaded = crate::scripted::ScriptedProvider::load_in(Some(&root), "providers/keyed/index.ts");
    let _ = std::fs::remove_dir_all(&root);
    let keyed = loaded.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(keyed.holder(), Some("service"));
    assert!(keyed.shared());
    assert!(crate::ways::shared(&keyed, " paired "));
    assert!(!crate::ways::shared(&keyed, "api_key"));
    assert_eq!(crate::ways::holder(&keyed, "paired"), crate::ways::PERSON);
    assert_eq!(keyed.ways(domain::Language::Portuguese)[0]["label"], "pt-BR");
    let pasted = keyed.pasted("api_key", &serde_json::json!({ "key": "k" }));
    assert_eq!(pasted.map(|config| config.api_key), Ok("api_key:k".to_owned()));
    let bare = fixture(
        "bare",
        &[("index.ts", r#"export function provider() { return { id: "bare", name: "Bare", access: "browser" }; }"#)],
    );
    assert_eq!(bare.holder(), None);
    assert!(!bare.shared());
    assert!(bare.ways(domain::Language::English).is_null());
    assert!(bare.pasted("api_key", &serde_json::Value::Null).is_err());
}

#[test]
fn a_kept_credential_says_its_way_and_the_way_s_holder_and_basis_follow_from_it() {
    let root = std::env::temp_dir().join(format!("ways-{}", uuid::Uuid::new_v4()));
    let folder = root.join("providers/plan");
    std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
    let declared = r#"
export function provider() { return { id: "plan", name: "Plan", access: "browser" }; }
export const ways = () => [
  { key: "seat", holder: "person" }, { key: "key" }, { key: "billed", holder: "person", basis: "api" },
];
export const connect = ({ fields }) => ({ api_key: fields.key, auth: { access_token: fields.key } });
"#;
    std::fs::write(folder.join("index.ts"), declared).unwrap_or_else(|error| panic!("{error}"));
    let loaded = crate::scripted::ScriptedProvider::load_in(Some(&root), "providers/plan/index.ts");
    let _ = std::fs::remove_dir_all(&root);
    let plan = loaded.unwrap_or_else(|error| panic!("{error}"));
    use crate::ways::{PERSON, SERVICE, basis, holder, method_of};
    use domain::billing::Basis;
    let kept = |method: &str| {
        plan.pasted(method, &serde_json::json!({ "key": "k" })).unwrap_or_else(|error| panic!("{error}"))
    };
    assert_eq!(kept(" key ").method, "key");
    let holders = ["", "seat", "key", "nope"].map(|method| holder(&plan, method));
    assert_eq!(holders, [PERSON, PERSON, SERVICE, SERVICE]);
    assert_eq!(basis(&plan, &kept("seat")), Basis::Subscription);
    assert_eq!(basis(&plan, &kept("key")), Basis::Api);
    assert_eq!(basis(&plan, &kept("billed")), Basis::Api);
    assert_eq!(basis(&plan, &crate::Config::default()), Basis::Subscription);
    let unmarked = crate::Config { method: String::new(), ..kept("key") };
    assert_eq!(method_of(&plan, &unmarked), "", "with several ways an unmarked key is not guessed");
}
