use std::sync::Arc;

use agent_engine::tools::{Workspace, clients, hosted};
use serde_json::json;
use store::{Application, Binding, Bindings, Repository, Store};

use crate::application::{ADD_REPOSITORY, live, offer};

fn stored(web: &str) -> Arc<Store> {
    let store = Arc::new(Store::in_memory(0).expect("store"));
    let application = Application {
        id: "app".into(),
        name: "Loja".into(),
        bindings: Bindings::new(),
        repositories: vec![Repository {
            id: "r1".into(),
            directory: web.into(),
            fields: [("run".to_owned(), json!(["bun dev"])), ("verify".to_owned(), json!(["bun test"]))].into(),
            bindings: Bindings::from([("code".to_owned(), Binding::new("c-code", "acme/web"))]),
            ..Repository::default()
        }],
        ..Application::default()
    };
    store.save_application(&application).expect("saved");
    store
}

fn call(store: &Arc<Store>, cwd: &std::path::Path, input: &serde_json::Value) -> agent_engine::tools::Outcome {
    let client = clients::fresh();
    offer(client, (store, None), "app".into(), None);
    let tools = hosted::tools(client);
    let tool = tools.iter().find(|tool| tool.spec().name == ADD_REPOSITORY).expect("offered");
    let mut workspace = Workspace::new(cwd);
    workspace.credentials.client = client;
    let outcome = tool.run(input, &workspace);
    clients::release(client);
    outcome
}

#[test]
fn an_agent_adds_a_new_repository_to_its_application_with_the_application_s_code_connection() {
    crate::kinds::declared_for_tests();
    let dir = tempfile::tempdir().expect("dir");
    let web = dir.path().join("web");
    let api = dir.path().join("api");
    std::fs::create_dir_all(&web).expect("web");
    std::fs::create_dir_all(&api).expect("api");
    let store = stored(&web.to_string_lossy());
    let input = json!({ "directory": "api", "repo": "acme/api", "run": "cargo run", "verify": ["cargo test", " "] });
    let outcome = call(&store, dir.path(), &input);
    assert!(!outcome.is_error, "{}", outcome.content);
    assert!(outcome.content.contains("Added"));
    let application = store.application("app").expect("read").expect("there");
    let added = application.repositories.last().expect("added");
    assert_eq!(application.repositories.len(), 2);
    assert_eq!(added.directory, api.to_string_lossy());
    assert_eq!(added.bound("code"), Some(&Binding::new("c-code", "acme/api")));
    assert_eq!(
        (added.lines("run"), added.lines("verify")),
        (vec!["cargo run".to_owned()], vec!["cargo test".to_owned()])
    );
    assert!(!added.id.is_empty() && added.id != "r1");
}

#[test]
fn a_known_directory_is_updated_in_place_and_keeps_what_was_left_out() {
    let dir = tempfile::tempdir().expect("dir");
    let store = stored(&dir.path().to_string_lossy());
    let input = json!({ "directory": dir.path().to_string_lossy(), "verify": ["bun test", "bun run lint"] });
    let outcome = call(&store, dir.path(), &input);
    assert!(outcome.content.contains("Updated"), "{}", outcome.content);
    let application = store.application("app").expect("read").expect("there");
    let [only] = application.repositories.as_slice() else { panic!("one repository") };
    assert_eq!((only.id.as_str(), only.lines("run").as_slice()), ("r1", ["bun dev".to_owned()].as_slice()));
    assert_eq!(only.lines("verify"), ["bun test", "bun run lint"]);
}

#[test]
fn a_directory_that_does_not_exist_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let store = stored("/src/web");
    let outcome = call(&store, dir.path(), &json!({ "directory": "nada" }));
    assert!(outcome.is_error);
    assert_eq!(store.application("app").expect("read").expect("there").repositories.len(), 1);
}

#[test]
fn later_steps_see_the_application_as_it_is_now_not_as_it_was_when_the_item_began() {
    let store = stored("/src/web");
    let input = json!({ "title": "x", "application": { "id": "app", "repositories": [] } });
    let seen = live(&store, &input);
    assert_eq!(seen["application"]["repositories"][0]["directory"], "/src/web");
    assert_eq!(seen["title"], "x");
    let other = json!({ "application": { "id": "gone", "repositories": [{ "id": "k" }] } });
    assert_eq!(live(&store, &other), other);
}

#[test]
fn with_no_declared_naming_binding_the_repo_given_by_the_agent_binds_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    let store = stored(&dir.path().to_string_lossy());
    let api = dir.path().join("api");
    std::fs::create_dir_all(&api).expect("api");
    let input = json!({ "directory": api.to_string_lossy(), "repo": "acme/api" });
    let outcome = call(&store, dir.path(), &input);
    assert!(!outcome.is_error, "{}", outcome.content);
    let application = store.application("app").expect("read").expect("there");
    let added = application.repositories.last().expect("added");
    assert!(added.bindings.is_empty(), "{:?}", added.bindings);
}
