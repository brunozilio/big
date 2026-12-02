use domain::connection::ConnectionId;
use jiff::Timestamp;
use serde_json::json;

use super::*;
use crate::contracts::{LEASE, LEASE_CALLBACK};
use crate::http::{FakeHttp, HttpResponse, Method};

mod configured;
mod identity;
mod labelled;
mod mcp;
mod remembered;
mod signed_in;
mod spoken_socket;

pub fn own_mcp() -> ScriptedProvider {
    let (_folder, loaded) = installed("mcp", include_str!("../../tests/fixtures/mcp.ts"));
    loaded.unwrap_or_else(|error| panic!("{error}"))
}

pub fn now() -> Timestamp {
    Timestamp::from_second(1_000).unwrap_or(Timestamp::UNIX_EPOCH)
}

pub fn creds(token: &str, settings: Value) -> Credentials {
    Credentials::new(&ConnectionId::from("c1"), token, settings)
}

#[test]
fn every_built_in_connector_loads_with_a_logo_and_only_actions_of_its_capabilities() {
    let entries = content::listed_in(None, FOLDER);
    for entry in entries.iter().filter(|path| path.ends_with(ENTRY)) {
        let provider = ScriptedProvider::load_in(None, entry).unwrap_or_else(|error| panic!("{error}"));
        let descriptor = provider.descriptor();
        assert!(descriptor.logo.starts_with("<svg"), "{entry}");
        assert!(!descriptor.actions.is_empty(), "{entry}");
        for action in &descriptor.actions {
            let capability = action.capability();
            assert!(capability.is_some_and(|c| descriptor.capabilities.contains(&c)), "{entry}: {}", action.name);
        }
    }
}

const SPOKEN: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
import { fetchJson, pick, unknownAction } from "sdk/connectors/index.ts";
export function provider() {
  return { schema_version: 2, name: "Spoken", capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [read("notes.list", object([]), object([]), looks())] };
}
export function presentation({ language }) {
  return { description: pick(language, "Your notes", "Tus notas", "Suas notas"), group: "notes", hidden: false };
}
export function accounts({ creds }, ctx) {
  return [fetchJson(ctx, { method: "GET", url: "https://notes.test/me", headers: { authorization: `Bearer ${creds.token}` } })];
}
export function call({ action }) {
  return unknownAction(action);
}
"#;

#[tokio::test]
async fn an_error_thrown_by_the_script_keeps_its_class() {
    let (_folder, provider) = installed("spoken", SPOKEN);
    let provider = provider.unwrap_or_else(|error| panic!("{error}"));
    let http = FakeHttp::new().once(Method::Get, "/me", 401, r#"{"error":"invalid_token"}"#);
    let refused = provider.accounts(&http, &creds("at", json!({}))).await;
    assert_eq!(refused.map_err(|error| error.class), Err(crate::error::ErrorClass::Auth));
    let unknown = provider.call(&http, &creds("at", json!({})), "desk.issue", &json!({}), "k").await;
    assert!(unknown.is_err_and(|error| error.message.contains("desk.issue")));
    let _ = HttpResponse::new(200, "");
}

const HEAVY: &str = r#"import { fetchJson, ActionError } from "sdk/connectors/index.ts";
import { looks, object, read } from "sdk/connectors/contracts.ts";
export function provider() {
  const keeps = object([]);
  return { schema_version: 2, name: "Heavy", capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [read("notes.get", object([]), keeps, looks()), read("notes.hold", object([]), keeps, looks())] };
}
export function call({ action }, ctx) {
  if (action === "notes.get") return fetchJson(ctx, { method: "GET", url: "https://heavy.test/page" });
  const held = [];
  for (;;) held.push(new Array(100000).fill(held.length));
}
"#;

#[tokio::test]
async fn a_huge_error_page_is_told_by_its_start_and_running_out_of_memory_is_said() {
    let (_folder, provider) = installed("heavy", HEAVY);
    let provider = provider.unwrap_or_else(|error| panic!("{error}"));
    let page = "<p>página</p>".repeat(150_000);
    let http = FakeHttp::new().once(Method::Get, "/page", 404, &page);
    let refused = provider.call(&http, &creds("at", json!({})), "notes.get", &json!({}), "k").await;
    let told = refused.map_err(|error| error.message).err().unwrap_or_default();
    assert!(told.starts_with("the service answered 404: <p>página</p>") && told.len() < 2000, "{told}");
    let refused = provider.call(&http, &creds("at", json!({})), "notes.hold", &json!({}), "k").await;
    let told = refused.map_err(|error| error.message).err().unwrap_or_default();
    assert!(told.to_lowercase().contains("memory"), "{told}");
}

#[test]
fn the_presentation_runs_the_script_once_per_language() {
    let (_folder, provider) = installed("spoken", SPOKEN);
    let provider = provider.unwrap_or_else(|error| panic!("{error}"));
    let started = std::time::Instant::now();
    let first = provider.presentation(Language::Portuguese);
    let ran = started.elapsed();
    let started = std::time::Instant::now();
    let again = provider.presentation(Language::Portuguese);
    let kept = started.elapsed();
    eprintln!("presentation: ran the script in {ran:?}, served again in {kept:?}");
    assert_eq!(first, again);
    let presented =
        |shown: &Vec<(String, Language, Value)>| shown.iter().filter(|(name, ..)| name == "presentation").count();
    assert_eq!(provider.shown.lock().map(|shown| presented(&shown)).unwrap_or_default(), 1);
    assert_ne!(provider.presentation(Language::English), first);
}

#[test]
fn connectors_load_together_in_the_listed_order() {
    let base = tempfile::tempdir().expect("folder");
    for name in ["zz-second", "aa-first"] {
        let dir = base.path().join(FOLDER).join(name);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join(ENTRY), SPOKEN.replace("name: \"Spoken\"", &format!("key: \"{name}\", name: \"Spoken\""))).expect("write");
    }
    assert!(content::use_links(vec![base.path().to_path_buf()]).is_ok());
    let started = std::time::Instant::now();
    let together: Vec<ProviderKey> = discover().iter().map(|provider| provider.descriptor().key).collect();
    let took_together = started.elapsed();
    let started = std::time::Instant::now();
    let one_by_one: Vec<ProviderKey> = entries()
        .iter()
        .filter_map(|entry| ScriptedProvider::load(entry).ok())
        .map(|provider| provider.descriptor().key)
        .collect();
    let took_alone = started.elapsed();
    eprintln!("{} connectors: together {took_together:?}, one by one {took_alone:?}", together.len());
    assert!(together.len() >= 2);
    assert_eq!(together, one_by_one);
}

#[test]
fn a_connector_that_stops_loading_keeps_its_last_version() {
    let base = tempfile::tempdir().expect("folder");
    let folder = base.path().join("connectors/kept");
    std::fs::create_dir_all(&folder).expect("dir");
    let source = r#"export const provider = () => ({ schema_version: 2, key: "kept", name: "Kept", capabilities: [], auth: { kind: "token", fields: [], form: "bearer" }, actions: [] });"#;
    std::fs::write(folder.join("index.ts"), source).expect("write");
    assert!(content::use_links(vec![base.path().to_path_buf()]).is_ok());
    let kept = |found: &[Arc<dyn Provider>]| found.iter().any(|known| known.descriptor().key.as_str() == "kept");
    let first = discover();
    let loads = ScriptedProvider::load("connectors/kept/index.ts").map(|_| ());
    assert!(kept(&first), "{loads:?}");
    std::fs::write(folder.join("index.ts"), "export const provider = ( {").expect("break");
    assert!(!kept(&discover()));
    assert!(kept(&discover_again(&first)));
}

#[test]
fn every_shipped_action_says_what_it_does_and_credentials_are_kept_secret() {
    for provider in discover() {
        let descriptor = provider.descriptor();
        for action in &descriptor.actions {
            assert!(!action.description.trim().is_empty(), "{}: {} has no description", descriptor.key, action.name);
            let host_only = matches!(action.name.as_str(), "code.git_credentials" | "audit.deliver")
                || action.name.rsplit_once('.').is_some_and(|(_, name)| name == LEASE || name == LEASE_CALLBACK);
            assert_eq!(action.secret, host_only, "{}: {}", descriptor.key, action.name);
        }
    }
}

#[test]
fn every_shipped_connector_loads_at_the_current_contract_and_declares_each_action_s_effects() {
    use domain::operation::{Kind, Visibility};
    for entry in entries() {
        let provider = ScriptedProvider::load(&entry).unwrap_or_else(|error| panic!("{entry}: {error}"));
        for action in &provider.descriptor().actions {
            assert!(!action.profile.effects.is_empty(), "{entry}: {} declares no effects", action.name);
            assert_eq!(action.writes, action.profile.acts(), "{entry}: {}", action.name);
            assert_eq!(action.hidden(), action.visibility == Visibility::Host, "{entry}: {}", action.name);
            if action.profile.effects.contains(&Kind::Pii) {
                assert!(action.profile.sensitive, "{entry}: {}", action.name);
            }
        }
    }
}

pub const FIXTURE: &str = r#"import { looks, object, read, write } from "sdk/connectors/contracts.ts";
export function provider() {
  const share = { effects: ["send-external", "pii"], risk: "medium", reversible: false, untrusted: false, sensitive: true, recipients: ["to"], freeText: ["body"], permission: { default: "ask", alwaysAsk: true } };
  return { schema_version: 2, name: "Fixture", capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [write("notes.share", object([["to", "array"], ["body", "string"]]), object([]), "native", share), read("notes.list", object([]), object([]), looks(true))] };
}
export function call() { return null; }
"#;

pub fn installed(name: &str, source: &str) -> (tempfile::TempDir, Result<ScriptedProvider, String>) {
    let folder = tempfile::tempdir().expect("folder");
    let dir = folder.path().join(format!("connectors/{name}"));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("index.ts"), source).expect("index");
    let loaded = ScriptedProvider::load_in(Some(folder.path()), &format!("connectors/{name}/index.ts"));
    (folder, loaded)
}

#[test]
fn a_connector_declares_what_an_action_sends_and_to_whom() {
    use domain::operation::Kind;
    let (_folder, fixture) = installed("fixture", FIXTURE);
    let fixture = fixture.unwrap_or_else(|error| panic!("{error}"));
    let share = fixture.descriptor().action("notes.share").cloned().expect("notes.share");
    assert_eq!(share.profile.effects, [Kind::SendExternal, Kind::Pii]);
    assert_eq!((share.recipients.as_slice(), share.permission.always_ask), (["to".to_owned()].as_slice(), true));
    let list = fixture.descriptor().action("notes.list").cloned().expect("notes.list");
    assert!(list.profile.untrusted && !list.profile.acts());
}

#[test]
fn a_first_contract_connector_is_brought_up_by_the_sdk_and_still_loads() {
    let old = "export function provider() {\n  return { schema_version: 1, name: \"Old\", capabilities: [\"x\"], auth: { kind: \"token\", fields: [] },\n    actions: [{ name: \"x.send\", input_schema: { type: \"object\" }, output_schema: {}, writes: true, idempotent: \"native\" }] };\n}\nexport function call() { return null; }\n";
    let (_folder, loaded) = installed("old", old);
    let send = loaded.unwrap_or_else(|error| panic!("{error}")).descriptor().actions[0].clone();
    assert_eq!(send.profile.effects, [domain::operation::Kind::Write]);
}

#[test]
fn a_connector_whose_write_declares_no_effects_does_not_load() {
    let source = "export function provider() {\n  return { schema_version: 2, name: \"Bare\", capabilities: [\"x\"], auth: { kind: \"token\", fields: [] },\n    actions: [{ name: \"x.send\", input_schema: { type: \"object\" }, output_schema: {}, writes: true, idempotent: \"native\", risk: \"high\", reversible: false, untrusted: false, sensitive: false }] };\n}\nexport function call() { return null; }\n";
    let (_folder, loaded) = installed("bare", source);
    let refused = loaded.err().unwrap_or_default();
    assert!(refused.contains("x.send writes but declares no effects"), "{refused}");
}

#[test]
fn a_connector_declares_what_the_models_working_on_its_data_must_meet() {
    let declared = FIXTURE.replace(
        "capabilities: [\"notes\"],",
        "capabilities: [\"notes\"], requires: { regions: [\"eu\"], noTraining: true, retentionDays: 0 },",
    );
    let (_folder, loaded) = installed("strict", &declared);
    let wanted =
        domain::data_policy::Requires { regions: Some(vec!["eu".into()]), no_training: true, retention_days: Some(0) };
    assert_eq!(loaded.unwrap_or_else(|error| panic!("{error}")).requires(), wanted);
    let (_folder, plain) = installed("fixture", FIXTURE);
    assert!(plain.unwrap_or_else(|error| panic!("{error}")).requires().is_empty());
}

const TOLD: &str = r#"import { looks, object, read, write } from "sdk/connectors/contracts.ts";
import { NO_PROJECT, messages as sdk, pick } from "sdk/connectors/index.ts";
export const NO_ROOM = "Choose the room.";
export function provider() {
  const keeps = { effects: ["write"], risk: "low", reversible: true, untrusted: false, sensitive: true };
  return { schema_version: 2, name: "Told", capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [{ ...write("notes.hook", object([["url", "string"], ["token", "string"]]), object([]), "native", keeps), secretFields: ["token"] }, read("notes.list", object([]), object([]), looks())] };
}
export function messages({ language }) {
  return { ...sdk({ language }), [NO_ROOM]: pick(language, NO_ROOM, "Elige la sala.", "Escolha a sala.") };
}
export function secretPatterns() {
  return { prefixes: [{ name: "told", prefix: "told_", min: 12 }], entropy: { minLength: 4, bits: 0.5 } };
}
export function call() { return null; }
"#;

#[test]
fn a_connector_tells_its_blockers_declares_its_token_shape_and_its_secret_fields() {
    use domain::Language;
    let (_folder, told) = installed("told", TOLD);
    let told = told.unwrap_or_else(|error| panic!("{error}"));
    let portuguese = told.messages(Language::Portuguese);
    assert_eq!(portuguese.get("Choose the room.").map(String::as_str), Some("Escolha a sala."));
    assert_eq!(portuguese.get("Choose the project.").map(String::as_str), Some("Escolha o projeto."));
    assert_eq!(told.messages(Language::Spanish).get("Choose the room.").map(String::as_str), Some("Elige la sala."));
    let declared = told.secret_patterns();
    assert_eq!(declared.prefixes.iter().map(|rule| rule.prefix.as_str()).collect::<Vec<_>>(), ["told_"]);
    assert_eq!(declared.shapes().entropy, None, "a connector cannot turn entropy on for everyone");
    let hook = told.descriptor().action("notes.hook").cloned().expect("notes.hook");
    assert_eq!(hook.secret_fields, ["token"]);
}

#[test]
fn compressed_data_is_opened_within_a_limit_and_skips_a_header() {
    use base64::Engine;
    let offline = super::host::Local;
    let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let opened = |arguments: serde_json::Value| offline.now("encoding.inflate", &arguments).expect("offered");
    let frame = [&b"head"[..], &[0x28, 0xb5, 0x2f, 0xfd, 0x20, 3, 25, 0, 0, b'h', 0xe9, 0]].concat();
    let asked = json!({ "data": encode(&frame), "from": "base64", "format": "zstd", "skip": 4, "to": "latin1" });
    assert_eq!(opened(asked), Ok(json!("h\u{e9}\u{0}")));
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut packed, &vec![0; 17 << 20]).expect("packed");
    let bomb = encode(&packed.finish().expect("packed"));
    let asked = json!({ "data": bomb, "from": "base64", "format": "gzip", "to": "latin1" });
    assert!(opened(asked).is_err_and(|error| error.contains("more than")));
    let broken = json!({ "data": encode(b"nothing"), "from": "base64", "format": "zstd" });
    assert!(opened(broken).is_err());
    assert!(opened(json!({ "data": "", "format": "rar" })).is_err());
}
