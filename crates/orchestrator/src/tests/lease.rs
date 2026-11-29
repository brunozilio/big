use std::sync::atomic::Ordering;

use serde_json::json;

use super::*;

const LEASED: &str = r#"
import { workflow } from "sdk";
export default workflow({
  name: "leased",
  async run(ctx) {
    const done = await ctx.agent("worker", "suba", { lease: "vault" });
    return { text: done.text };
  },
});
"#;

const NAMED: &str = r#"
import { workflow } from "sdk";
export default workflow({
  name: "leased",
  async run(ctx) {
    const done = await ctx.agent("worker", "suba", { lease: { capability: "vault", connection: "vault-prod" } });
    return { text: done.text };
  },
});
"#;

const CAUGHT: &str = r#"
import { workflow } from "sdk";
export default workflow({
  name: "leased",
  async run(ctx) {
    try {
      await ctx.agent("worker", "suba", { lease: "vault" });
      return { ran: true };
    } catch (error) {
      return { failed: error.kind };
    }
  },
});
"#;

fn variable(request: &PromptRequest, name: &str) -> Option<String> {
    request.host.environment.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone())
}

async fn first_request(world: &World) -> PromptRequest {
    eventually(|| world.engine.requests().into_iter().next()).await.expect("the agent started")
}

fn declaring(world: &World) {
    world.provider.always(
        "vault.lease",
        json!({
            "env": { "VAULT_CONFIG": "{file:settings}", "VAULT_MODE": "leased" },
            "files": { "settings": "helper = {command}" },
            "callback": true,
        }),
    );
    world.provider.always("vault.lease_callback", json!({ "body": "{\"secret\":\"s3\"}", "type": "application/json" }));
}

fn leased_call(world: &World) -> Value {
    let calls = world.provider.calls.lock().expect("lock").clone();
    calls.into_iter().find(|(name, _, _)| name == "vault.lease").map(|(_, args, _)| args).expect("lease asked")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_with_a_lease_gets_the_variables_and_private_files_the_connector_declares_while_it_runs() {
    let mut world = World::new();
    world.vault = true;
    world.engine.state.hold.store(true, Ordering::SeqCst);
    declaring(&world);
    world.workflow("leased", LEASED);
    let kernel = world.start().await;
    let id = kernel.create_item("leased", json!({})).expect("item");
    let request = first_request(&world).await;
    assert_eq!(variable(&request, "VAULT_MODE").as_deref(), Some("leased"));
    let file = PathBuf::from(variable(&request, "VAULT_CONFIG").expect("file variable"));
    assert_eq!(std::fs::read_to_string(&file).expect("file"), "helper = {command}");
    let asked = leased_call(&world);
    let url = asked["callback"]["url"].as_str().expect("url").to_owned();
    let prefix = format!("{SERVER}{}", crate::LEASE_CALLBACK_PATH);
    assert!(url.starts_with(&prefix), "{url}");
    let command = asked["callback"]["command"].as_str().expect("command");
    assert!(command.ends_with(&format!(" {} {url}", crate::LEASE_FETCH_COMMAND)), "{command}");
    let token = url.trim_start_matches(&prefix).to_owned();
    let answer = kernel.lease_callback(&token).await.expect("answer");
    assert_eq!(answer, crate::LeaseAnswer { body: "{\"secret\":\"s3\"}".into(), kind: "application/json".into() });
    assert!(kernel.lease_callback(&token).await.is_ok(), "the callback answers while the agent runs");
    world.engine.state.hold.store(false, Ordering::SeqCst);
    let item = ended(&kernel, &id).await;
    assert_eq!(output(&item), json!({ "text": "feito 1" }));
    assert!(matches!(kernel.lease_callback(&token).await, Err(crate::Error::UnknownLeaseToken)));
    assert!(!file.exists(), "the files are gone once the agent ends");
    assert_eq!(world.provider.count("vault.lease_callback"), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lease_without_a_callback_keeps_no_token() {
    let mut world = World::new();
    world.vault = true;
    world.engine.state.hold.store(true, Ordering::SeqCst);
    world.provider.always("vault.lease", json!({ "env": { "VAULT_MODE": "plain" } }));
    world.workflow("leased", LEASED);
    let kernel = world.start().await;
    let id = kernel.create_item("leased", json!({})).expect("item");
    let request = first_request(&world).await;
    assert_eq!(variable(&request, "VAULT_MODE").as_deref(), Some("plain"));
    let url = leased_call(&world)["callback"]["url"].as_str().expect("url").to_owned();
    let token = url.rsplit('/').next().expect("token").to_owned();
    assert!(matches!(kernel.lease_callback(&token).await, Err(crate::Error::UnknownLeaseToken)));
    world.engine.state.hold.store(false, Ordering::SeqCst);
    ended(&kernel, &id).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lease_that_declares_a_bad_file_fails_the_step_and_writes_nothing() {
    let mut world = World::new();
    world.vault = true;
    world.provider.always("vault.lease", json!({ "files": { "../escape": "x" } }));
    world.workflow("leased", CAUGHT);
    let kernel = world.start().await;
    let id = kernel.create_item("leased", json!({})).expect("item");
    let item = ended(&kernel, &id).await;
    assert_eq!(output(&item), json!({ "failed": "permanent" }));
    assert!(world.engine.requests().is_empty());
    assert!(!world.dir.path().join("data").join("escape").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_connection_an_agent_that_only_may_use_the_lease_runs_without_one() {
    let world = World::new();
    world.workflow("leased", LEASED);
    let kernel = world.start().await;
    let id = kernel.create_item("leased", json!({})).expect("item");
    let item = ended(&kernel, &id).await;
    assert!(item.impediment.is_none());
    assert!(world.engine.requests()[0].host.environment.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_names_a_connection_for_its_lease_waits_for_it() {
    let world = World::new();
    world.workflow("leased", NAMED);
    let kernel = world.start().await;
    let id = kernel.create_item("leased", json!({})).expect("item");
    let item = until(&kernel, &id, |item| item.impediment.is_some()).await;
    let reason = item.impediment.and_then(|found| found.reason).unwrap_or_default();
    assert!(reason.starts_with(crate::NEEDS_CONNECTION), "{reason}");
    assert!(world.engine.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_token_has_no_answer() {
    let world = World::new();
    let kernel = world.start().await;
    assert!(matches!(kernel.lease_callback("nope").await, Err(crate::Error::UnknownLeaseToken)));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lease_gets_the_binding_chosen_for_its_application() {
    let mut world = World::new();
    world.vault = true;
    world.provider.always("vault.lease", json!({ "env": {} }));
    let chosen = store::Binding::new("vault1", "team/reader");
    let bindings = store::Bindings::from([("vault".to_owned(), chosen)]);
    let application = store::Application { id: "app".into(), name: "Loja".into(), bindings, ..Default::default() };
    world.store().save_application(&application).expect("application");
    world.workflow("leased", LEASED);
    let kernel = world.start().await;
    let id = kernel.create_item("leased", json!({ "application": { "id": "app" } })).expect("item");
    ended(&kernel, &id).await;
    let asked = leased_call(&world);
    assert_eq!(asked["binding"], "team/reader", "{asked}");
    assert!(asked["callback"]["url"].is_string());
}
