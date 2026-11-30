use serde_json::json;

use super::*;
use crate::approval::PermissionMode;

fn roles(pairs: &[(&str, &str)]) -> ModelRoles {
    let mut roles = ModelRoles::default();
    for (role, model) in pairs {
        roles.set(role, Some((*model).to_owned()));
    }
    roles
}

fn shipped() -> Tiers {
    Tiers::read(&json!([
        { "name": "main", "about": "the session's model", "session": true },
        { "name": "plan", "about": "plan mode", "modes": ["plan"], "agents": ["Plan"] },
        { "name": "explore", "about": "the Explore agent", "agents": "Explore", "fallback": "small" },
        { "name": "small", "about": "chores", "purposes": ["background"] },
    ]))
}

#[test]
fn tiers_are_read_from_content_and_the_session_tier_is_no_role() {
    let tiers = Tiers::read(&json!([
        { "name": " Review ", "about": "reviews", "fallback": " Plan " },
        { "name": "review", "about": "a repeat is left out" },
        { "name": "" },
        "not a tier",
        { "name": "main", "session": true },
    ]));
    let names: Vec<&str> = tiers.all().iter().map(|spec| spec.name.as_str()).collect();
    assert_eq!(names, ["review", "main"]);
    assert_eq!(tiers.find("REVIEW").and_then(|spec| spec.fallback.as_deref()), Some("plan"));
    assert_eq!(tiers.role(" Review "), Some(ModelRole::named("review")));
    assert_eq!(tiers.role("main"), None);
    assert_eq!(tiers.roles().count(), 1);
}

#[test]
fn planning_turns_use_the_plan_model_and_the_rest_use_the_session_model() {
    let set = roles(&[("plan", "acme:opus")]);
    assert_eq!(set.for_turn(&shipped(), "zeta:zeta-4", PermissionMode::Plan, None), "acme:opus");
    assert_eq!(set.for_turn(&shipped(), "zeta:zeta-4", PermissionMode::Auto, None), "zeta:zeta-4");
    assert_eq!(ModelRoles::default().for_turn(&shipped(), "zeta:zeta-4", PermissionMode::Plan, None), "zeta:zeta-4");
}

#[test]
fn the_plan_and_explore_agents_take_their_role_and_explore_falls_back_to_the_small_model() {
    let set = roles(&[("plan", "p")]);
    assert_eq!(set.for_agent(&shipped(), "Plan", Some("s")), Some("p"));
    assert_eq!(set.for_agent(&shipped(), "Explore", Some("s")), Some("s"));
    assert_eq!(roles(&[("explore", "e")]).for_agent(&shipped(), "Explore", Some("s")), Some("e"));
    assert_eq!(set.for_agent(&shipped(), "general-purpose", Some("s")), None);
}

#[test]
fn clearing_a_role_forgets_it_and_blank_names_are_never_kept() {
    let mut set = roles(&[("plan", "p")]);
    set.set("plan", None);
    set.set("small", Some("  ".into()));
    assert_eq!(set, ModelRoles::default());
}

#[test]
fn roles_round_trip_as_an_object_keyed_by_role_name() {
    let set = roles(&[("Explore", "e"), ("small", "s"), ("review", "r")]);
    let json = serde_json::to_value(&set).expect("serialize");
    assert_eq!(json, json!({"explore": "e", "review": "r", "small": "s"}));
    assert_eq!(serde_json::from_value::<ModelRoles>(json).expect("deserialize"), set);
}

#[test]
fn a_tier_named_by_content_resolves_to_the_role_s_model_or_else_the_session_s() {
    let tiers = shipped();
    let set = roles(&[("plan", "p")]);
    assert_eq!(set.for_tier(&tiers, " Main ", "main", Some("tiny")), "main");
    assert_eq!(set.for_tier(&tiers, "plan", "main", Some("tiny")), "p");
    assert_eq!(set.for_tier(&tiers, "explore", "main", Some("tiny")), "tiny");
    assert_eq!(set.for_tier(&tiers, "small", "main", Some("tiny")), "tiny");
    assert_eq!(ModelRoles::default().for_tier(&tiers, "small", "main", None), "main");
    assert_eq!(ModelRoles::default().for_tier(&tiers, "plan", "main", None), "main");
    assert_eq!(roles(&[("small", "s")]).for_tier(&tiers, "small", "main", None), "s");
}

#[test]
fn a_tier_the_user_adds_resolves_through_its_fallback_and_a_loop_ends_at_the_session() {
    let tiers = Tiers::read(&json!([
        { "name": "review", "fallback": "plan" },
        { "name": "plan" },
        { "name": "a", "fallback": "b" },
        { "name": "b", "fallback": "a" },
    ]));
    assert_eq!(roles(&[("review", "r")]).for_tier(&tiers, "review", "main", None), "r");
    assert_eq!(roles(&[("plan", "p")]).for_tier(&tiers, "review", "main", None), "p");
    assert_eq!(ModelRoles::default().for_tier(&tiers, "review", "main", None), "main");
    assert_eq!(ModelRoles::default().for_tier(&tiers, "a", "main", None), "main");
    assert_eq!(ModelRoles::default().for_tier(&tiers, "unknown", "main", None), "main");
}

#[test]
fn a_role_is_parsed_against_the_declared_tiers() {
    Tiers::declare(Arc::new(shipped()));
    assert_eq!(ModelRole::parse(" Explore "), Some(ModelRole::named("explore")));
    assert_eq!(ModelRole::parse("main"), None);
    assert_eq!(ModelRole::parse("implement"), None);
}

#[test]
fn a_tier_weighs_what_it_declares_or_what_the_tier_it_falls_back_to_declares() {
    let tiers = Tiers::read(&json!([
        { "name": "main", "session": true },
        { "name": "search", "fallback": "chores" },
        { "name": "chores", "weight": "light" },
        { "name": "deep", "fallback": "chores", "weight": "heavy" },
        { "name": "round", "fallback": "around" },
        { "name": "around", "fallback": "round" },
    ]));
    let weights = ["main", "search", "chores", "deep", "round", "unknown"].map(|tier| tiers.weight(tier));
    assert_eq!(weights, [None, Some("light"), Some("light"), Some("heavy"), None, None]);
}

fn renamed() -> Tiers {
    Tiers::read(&json!([
        { "name": "session", "aliases": "main", "session": true },
        { "name": "think", "aliases": ["plan"], "modes": ["plan", "ask"], "agents": ["architect"] },
        { "name": "look", "aliases": ["explore"], "agents": ["scout"], "fallback": "chores" },
        { "name": "chores", "aliases": ["small"], "purposes": ["background"], "weight": "light" },
    ]))
}

#[test]
fn renamed_tiers_serve_the_same_purposes_and_answer_to_their_old_names() {
    let tiers = renamed();
    let stored = roles(&[("plan", "p"), ("small", "s")]).settled(&tiers);
    assert_eq!(stored, roles(&[("think", "p"), ("chores", "s")]));
    assert_eq!(stored.for_turn(&tiers, "main-model", PermissionMode::Plan, None), "p");
    assert_eq!(stored.for_turn(&tiers, "main-model", PermissionMode::Ask, None), "p");
    assert_eq!(stored.for_turn(&tiers, "main-model", PermissionMode::Auto, None), "main-model");
    assert_eq!(stored.for_agent(&tiers, "architect", None), Some("p"));
    assert_eq!(stored.for_agent(&tiers, "scout", Some("tiny")), Some("tiny"));
    assert_eq!(stored.for_agent(&tiers, "Explore", Some("tiny")), None);
    assert_eq!(stored.for_background(&tiers), Some("s"));
    assert_eq!(stored.for_tier(&tiers, "explore", "main-model", None), "s");
    assert_eq!(stored.for_tier(&tiers, "main", "main-model", None), "main-model");
    assert_eq!(tiers.role("plan"), Some(ModelRole::named("think")));
    assert_eq!((tiers.role("main"), tiers.weight("explore")), (None, Some("light")));
    assert!(tiers.is_background("small") && !tiers.is_background("plan"));
    let both = roles(&[("small", "old"), ("chores", "new")]).settled(&tiers);
    assert_eq!(both, roles(&[("chores", "new")]), "the name in use wins over the old one");
}

#[test]
fn a_name_in_use_wins_over_the_same_alias() {
    let tiers = Tiers::read(&json!([{ "name": "chores", "aliases": ["small"] }, { "name": "small" }]));
    assert_eq!(tiers.find("small").map(|spec| spec.name.as_str()), Some("small"));
}

#[test]
fn an_added_tier_takes_a_purpose_and_walks_its_fallback() {
    let tiers = Tiers::read(&json!([
        { "name": "main", "session": true },
        { "name": "review", "modes": ["auto"], "agents": ["reviewer"], "fallback": "deep" },
        { "name": "deep", "purposes": ["background"], "fallback": "main" },
    ]));
    let set = roles(&[("deep", "d")]);
    assert_eq!(set.for_turn(&tiers, "m", PermissionMode::Auto, Some("d")), "d");
    assert_eq!(roles(&[("review", "r")]).for_agent(&tiers, "reviewer", None), Some("r"));
    assert_eq!(set.for_background(&tiers), Some("d"));
    assert_eq!(ModelRoles::default().for_agent(&tiers, "reviewer", None), None, "ends at the session's model");
}

#[test]
fn a_purpose_no_tier_declares_stays_on_the_session_s_model() {
    let tiers = Tiers::read(&json!([
        { "name": "main", "session": true },
        { "name": "plan" },
        { "name": "small", "purposes": ["something else"] },
    ]));
    let set = roles(&[("plan", "p"), ("small", "s")]);
    assert_eq!(set.for_turn(&tiers, "m", PermissionMode::Plan, Some("s")), "m");
    assert_eq!(set.for_agent(&tiers, "Explore", Some("s")), None);
    assert_eq!((tiers.background(), set.for_background(&tiers)), (None, None));
    let own = Tiers::read(&json!([{ "name": "main", "session": true, "purposes": ["background"] }]));
    assert_eq!(own.background(), None, "the session's own model is no separate model");
}

#[test]
fn an_older_list_that_declares_nothing_inherits_what_each_tier_is_for() {
    let older = || Tiers::read(&json!([
        { "name": "main", "session": true },
        { "name": "plan", "about": "mine" },
        { "name": "review" },
    ]));
    let tiers = older().inheriting([shipped()]);
    let set = roles(&[("plan", "p"), ("small", "s")]);
    assert_eq!(set.for_turn(&tiers, "m", PermissionMode::Plan, None), "p");
    assert_eq!(tiers.serving(Purpose::Agent("Plan")).map(|spec| spec.about.as_str()), Some("mine"));
    assert_eq!(set.for_background(&tiers), Some("s"), "a tier the older list dropped still serves");
    assert_eq!(set.for_agent(&tiers, "Explore", Some("tiny")), Some("tiny"));
    assert_eq!(tiers.all().len(), 3, "and is not listed again");
    assert_eq!((tiers.find("small"), tiers.role("small")), (None, None));
    let declared = Tiers::read(&json!([{ "name": "plan", "modes": [] }])).inheriting([shipped()]);
    assert_eq!(declared.serving(Purpose::Mode(PermissionMode::Plan)), None, "a list that declares is taken as it is");
    assert_eq!(declared.find("explore"), None);
    assert_eq!(roles(&[("small", "s")]).for_tier(&declared, "explore", "m", None), "s", "a removed tier still resolves");
    assert_eq!(ModelRoles::default().for_tier(&declared, "explore", "m", None), "m");
}

#[test]
fn each_feature_is_named_once_and_a_purpose_not_mapped_is_served_by_the_group() {
    for spec in &FEATURES {
        assert_eq!(serde_json::to_value(spec.feature).expect("json"), spec.name);
        assert_eq!((Feature::named(spec.name), spec.feature.name()), (Some(spec.feature), spec.name));
        assert!(spec.label.iter().all(|label| !label.is_empty()));
    }
    let names: std::collections::BTreeSet<&str> = purposes().collect();
    assert_eq!(names.len(), FEATURES.len() + 1);
    let tiers = Tiers::read(&json!([
        { "name": "main", "session": true, "purposes": ["recap"] },
        { "name": "small", "purposes": ["background", "reading"] },
        { "name": "quick", "purposes": "Title" },
    ]));
    let served = |feature| tiers.for_feature(feature).map(|spec| spec.name.as_str());
    assert_eq!(served(Feature::Title), Some("quick"));
    assert_eq!(served(Feature::Recap), Some("main"));
    assert_eq!(served(Feature::Reading), Some("small"));
    assert_eq!(served(Feature::DeviceTools), Some("small"));
    assert_eq!((tiers.own(Feature::Reading), tiers.own(Feature::DeviceTools)), (None, None));
    assert_eq!(Tiers::default().for_feature(Feature::Title), None);
    assert_eq!(served(Feature::Stuck), None, "an agent that is stuck is not moved to the background's model");
    let strong = Tiers::read(&json!([{ "name": "small", "purposes": ["background"] }, { "name": "strong", "purposes": ["stuck"] }]));
    assert_eq!(strong.for_feature(Feature::Stuck).map(|spec| spec.name.as_str()), Some("strong"));
}

#[test]
fn a_purpose_that_does_not_exist_is_listed_and_the_others_still_hold() {
    let tiers = Tiers::read(&json!([{ "name": "small", "purposes": ["background", "titels"] }, { "name": "x", "purposes": ["nothing"] }]));
    assert_eq!(tiers.unknown_purposes(), [("small", "titels"), ("x", "nothing")]);
    assert_eq!(tiers.background().map(|spec| spec.name.as_str()), Some("small"));
}

#[test]
fn a_model_is_set_by_a_tier_s_name_before_a_purpose_s() {
    let tiers = Tiers::read(&json!([
        { "name": "main", "session": true }, { "name": "small", "purposes": ["background"] }, { "name": "title" },
    ]));
    assert_eq!(tiers.role_named("Small").as_deref(), Some("small"));
    assert_eq!(tiers.role_named("background").as_deref(), Some("small"));
    assert_eq!(tiers.role_named("title").as_deref(), Some("title"), "a tier of that name takes it");
    assert_eq!(tiers.role_named("reading").as_deref(), Some("purpose:reading"));
    assert_eq!((tiers.role_named("main"), tiers.role_named("nothing")), (None, None));
    assert_eq!(Tiers::default().role_named("background").as_deref(), Some("purpose:background"));
}
