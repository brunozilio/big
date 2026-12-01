#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use support::{World, fixture};

fn folder(world: &World, name: &str) -> String {
    let path = world.dir.path().join(name);
    std::fs::create_dir_all(&path).expect("dir");
    std::fs::canonicalize(path).expect("path").to_string_lossy().into_owned()
}

fn steady(listed: &Value) -> Value {
    let mut kept = listed.clone();
    for (at, application) in kept.as_array_mut().into_iter().flatten().enumerate() {
        application["id"] = json!(format!("app-{at}"));
        application["revision"] = json!(format!("revision-{at}"));
        for (place, repository) in application["repositories"].as_array_mut().into_iter().flatten().enumerate() {
            repository["id"] = json!(format!("repo-{at}-{place}"));
            let name =
                repository["directory"].as_str().and_then(|dir| dir.rsplit('/').next()).unwrap_or_default().to_owned();
            repository["directory"] = json!(format!("/projetos/{name}"));
        }
    }
    kept
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_run_starts_without_any_application() {
    let world = World::new().await;
    let launch = world.dir.path().join("repo");
    let done = platform::git::command(&launch).args(["init", "-q"]).output();
    assert!(done.is_ok_and(|done| done.status.success()));
    assert_eq!(world.get("/api/applications").await, json!([]), "the onboarding asks for the first one");
}

#[tokio::test(flavor = "multi_thread")]
async fn applications_are_created_changed_checked_and_removed() {
    support::declare_repositories();
    let world = World::new().await;
    let (web, api) = (folder(&world, "web"), folder(&world, "api"));
    let body = json!({
        "name": " Loja ", "bindings": { "desk": { "connection": "c1", "value": "APP" } },
        "repositories": [
            { "bindings": { "code": { "connection": "c1", "value": "acme/web" } }, "directory": web, "run": [" bun api ", "bun web", ""],
              "verify": ["bun test", " "], "suite": [" make suite ", ""], "suiteFolder": "/suite/" },
            { "directory": api, "run": "", "verify": [] },
        ],
        "env": { " BASE_URL ": "http://localhost:3000", "": "x" },
    });
    let (status, made) = world.send(Method::POST, "/api/applications", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["name"], "Loja");
    assert_eq!(made["repositories"][0]["verify"], json!(["bun test"]));
    assert_eq!(made["repositories"][0]["run"], json!(["bun api", "bun web"]));
    assert_eq!(made["repositories"][1]["run"], Value::Null, "a blank field is left out");
    assert_eq!(made["repositories"][0]["suite"], json!(["make suite"]));
    assert_eq!(made["repositories"][0]["suiteFolder"], "suite");
    assert_eq!(made["env"], json!({ "BASE_URL": "http://localhost:3000" }));
    let ids: Vec<&str> =
        made["repositories"].as_array().expect("repos").iter().filter_map(|repo| repo["id"].as_str()).collect();
    assert!(ids.len() == 2 && ids[0] != ids[1] && !ids[0].is_empty());
    let id = made["id"].as_str().expect("id").to_owned();

    let mut changed = made.clone();
    changed["name"] = json!("Loja nova");
    let (status, saved) = world.send(Method::PUT, &format!("/api/applications/{id}"), Some(changed)).await;
    assert_eq!((status, saved["name"].as_str()), (StatusCode::OK, Some("Loja nova")));
    assert_eq!(saved["repositories"][0]["id"], made["repositories"][0]["id"]);
    let mut late = made.clone();
    late["name"] = json!("Atrasada");
    let (status, told) = world.send(Method::PUT, &format!("/api/applications/{id}"), Some(late)).await;
    assert_eq!((status, &told["error"]["code"]), (StatusCode::CONFLICT, &json!("overtaken")));
    assert_eq!(world.get("/api/applications").await[0]["name"], "Loja nova");
    assert_eq!(world.get("/api/applications").await[0]["revision"], saved["revision"]);
    let listed = world.get("/api/applications").await;
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "only what was made, nothing seeded");
    fixture("applications", &steady(&listed));

    let nameless = json!({ "name": " ", "repositories": body["repositories"] });
    assert_eq!(world.send(Method::POST, "/api/applications", Some(nameless)).await.0, StatusCode::BAD_REQUEST);
    let mut bad_name = body.clone();
    bad_name["env"] = json!({ "BASE URL": "x" });
    assert_eq!(world.send(Method::POST, "/api/applications", Some(bad_name)).await.0, StatusCode::BAD_REQUEST);
    let mut outside = body.clone();
    outside["repositories"][0]["suiteFolder"] = json!("../fora");
    assert_eq!(world.send(Method::POST, "/api/applications", Some(outside)).await.0, StatusCode::BAD_REQUEST);
    let lost = json!({ "name": "x", "repositories": [{ "directory": "/não/existe" }] });
    let (status, error) = world.send(Method::POST, "/api/applications", Some(lost)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error["error"]["message"].as_str().is_some_and(|text| text.contains("não existe")));
    assert_eq!(world.send(Method::PUT, "/api/applications/zz", Some(made.clone())).await.0, StatusCode::NOT_FOUND);
    assert_eq!(world.send(Method::DELETE, &format!("/api/applications/{id}"), None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(world.send(Method::DELETE, &format!("/api/applications/{id}"), None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_item_keeps_a_snapshot_of_its_application_and_its_space() {
    let world = World::new().await;
    let web = support::app_folder(world.dir.path(), "web");
    let body = json!({
        "name": "Loja", "bindings": { "desk": { "connection": "c1", "value": "APP" } },
        "repositories": [{ "bindings": { "code": { "connection": "c1", "value": "acme/web" } }, "directory": web, "verify": ["true"] }],
        "env": { "API_TOKEN": "segredo" },
    });
    let made = world.send(Method::POST, "/api/applications", Some(body)).await.1;
    let item =
        json!({ "text": "Exportar", "issue": null, "model": "auto", "attachments": [], "application": made["id"] });
    let (status, created) = world.send(Method::POST, "/api/items", Some(item)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = domain::workflow::ItemId::from(created["id"].as_str().expect("id"));
    let kept = world.handle.item(&id).expect("store").expect("item");
    assert_eq!((kept.input["project"].as_str(), kept.input["connection"].as_str()), (None, None), "the steps read the bindings");
    assert_eq!(kept.input["application"]["name"], "Loja");
    assert!(kept.input["application"].get("env").is_none(), "the variables stay with the application, not in the item");
    assert_eq!(
        kept.input["application"]["repositories"][0]["bindings"]["code"]["capabilities"],
        json!(["desk", "code", "belts"])
    );
    assert_eq!(kept.input["application"]["repositories"][0]["directory"], json!(web));

    let from_issue = json!({ "text": "", "sources": [{ "kind": "issue", "connection": "c1", "subject": "K-1" }], "model": "auto",
        "attachments": [], "application": made["id"] });
    let (status, created) = world.send(Method::POST, "/api/items", Some(from_issue)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = domain::workflow::ItemId::from(created["id"].as_str().expect("id"));
    let kept = world.handle.item(&id).expect("store").expect("item");
    assert_eq!(kept.input["type"], "Bug", "the issue's type reaches the workflow's branch rule");

    let gone = json!({ "text": "x", "issue": null, "model": "auto", "attachments": [], "application": "zz" });
    assert_eq!(world.send(Method::POST, "/api/items", Some(gone)).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_folder_browser_lists_subfolders_and_tells_the_repositories() {
    let world = World::new().await;
    let root = folder(&world, "pastas");
    std::fs::create_dir_all(format!("{root}/b-projeto/.git")).expect("dir");
    std::fs::create_dir_all(format!("{root}/a-docs")).expect("dir");
    std::fs::create_dir_all(format!("{root}/.oculta")).expect("dir");
    std::fs::write(format!("{root}/arquivo.txt"), "x").expect("file");
    let listed = world.get(&format!("/api/fs/dirs?path={root}")).await;
    assert_eq!(listed["path"], json!(root));
    assert_eq!(listed["repo"], false);
    let names: Vec<(&str, bool)> = listed["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|entry| (entry["name"].as_str().unwrap_or_default(), entry["repo"].as_bool().unwrap_or_default()))
        .collect();
    assert_eq!(names, [("a-docs", false), ("b-projeto", true)]);
    assert!(listed["parent"].as_str().is_some_and(|parent| root.starts_with(parent)));
    let home = world.get("/api/fs/dirs").await;
    assert_eq!(home["path"], home["home"]);
    assert_eq!(world.send(Method::GET, "/api/fs/dirs?path=relativo", None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(world.send(Method::GET, &format!("/api/fs/dirs?path={root}/nada"), None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_lists_the_repositories_of_a_code_connection() {
    let world = World::new().await;
    let body = json!({ "action": "code.repos", "args": { "query": "web" } });
    let (status, listed) = world.send(Method::POST, "/api/connections/c1/call", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(
        listed,
        json!([{ "id": "10", "ref": "acme/web", "name": "web", "url": "https://code.test/acme/web",
                 "default_branch": "main", "private": true }]),
        "the connector's answer reaches the page as it is"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_application_keeps_the_binding_its_agents_lease_with() {
    let world = World::new().await;
    let mut record = world.store.connections().expect("connections").into_iter().next().expect("c1");
    record.capabilities.push("vault".into());
    world.store.save_connection(&record).expect("vault");
    let web = folder(&world, "web");
    let body = json!({
        "name": "Loja", "bindings": { "vault": { "connection": " c1 ", "value": " team/reader " } },
        "repositories": [{ "directory": web }],
    });
    let (status, made) = world.send(Method::POST, "/api/applications", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["bindings"]["vault"], json!({ "connection": "c1", "value": "team/reader" }));
    let id = made["id"].as_str().expect("id").to_owned();
    let kept = world.store.application(&id).expect("read").expect("there");
    assert_eq!(kept.bound("vault").map(|chosen| chosen.value.as_str()), Some("team/reader"));

    let mut cleared = made.clone();
    cleared["bindings"]["vault"] = json!({ "connection": "c1", "value": " " });
    let (status, saved) = world.send(Method::PUT, &format!("/api/applications/{id}"), Some(cleared)).await;
    assert_eq!(
        (status, saved["bindings"]["vault"].clone()),
        (StatusCode::OK, Value::Null),
        "no choice is the connection's default"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_reads_the_quality_and_security_reports_but_never_a_lease() {
    let world = World::new().await;
    let mut record = world.store.connections().expect("connections").into_iter().next().expect("c1");
    record.capabilities.extend(["quality".into(), "security".into(), "vault".into()]);
    world.store.save_connection(&record).expect("capabilities");
    let ask = |action: &str, args: Value| json!({ "action": action, "args": args });
    let quality = ask("quality.report", json!({ "project": "acme_web", "branch": "main" }));
    let (status, report) = world.send(Method::POST, "/api/connections/c1/call", Some(quality)).await;
    assert_eq!((status, &report["gate"]), (StatusCode::OK, &json!("passed")), "{report}");
    let security = ask("security.findings", json!({ "project": "guid", "open": true }));
    let (status, findings) = world.send(Method::POST, "/api/connections/c1/call", Some(security)).await;
    assert_eq!((status, &findings[0]["id"]), (StatusCode::OK, &json!("11")), "{findings}");
    let secret = ask("vault.lease", json!({}));
    assert_eq!(world.send(Method::POST, "/api/connections/c1/call", Some(secret)).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn skipping_the_onboarding_is_kept_by_the_server() {
    let world = World::new().await;
    assert_eq!(world.get("/api/onboarding").await, json!({ "skipped": false }));
    let (status, kept) = world.send(Method::PUT, "/api/onboarding", Some(json!({ "skipped": true }))).await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    assert_eq!(kept, json!({ "skipped": true }));
    assert_eq!(world.get("/api/onboarding").await, json!({ "skipped": true }));
    let (status, _) = world.send(Method::PUT, "/api/onboarding", Some(json!({ "skipped": "yes" }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_discovered_through_one_model_call_and_nothing_is_saved() {
    let world = World::new().await;
    let place = folder(&world, "web");
    let ask = |directory: &str| json!({ "directory": directory });
    let (status, empty) = world.send(Method::POST, "/api/repositories/discover", Some(ask(&place))).await;
    assert_eq!((status, &empty), (StatusCode::OK, &json!({ "kind": null, "fields": {}, "variables": [] })));
    assert!(world.engine.requests().is_empty(), "with nothing to read no model is asked");
    std::fs::write(std::path::Path::new(&place).join(brand::INSTRUCTIONS), "use make").expect("notes");
    let (status, found) = world.send(Method::POST, "/api/repositories/discover", Some(ask(&place))).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["fields"], json!({}), "what the content does not declare is left out");
    let asked = world.engine.requests();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].prompt.text.contains("use make"));
    assert_eq!(world.get("/api/applications").await, json!([]));
    let gone = world.send(Method::POST, "/api/repositories/discover", Some(ask("/nowhere/at/all"))).await;
    assert_eq!(gone.0, StatusCode::NOT_FOUND);
}
