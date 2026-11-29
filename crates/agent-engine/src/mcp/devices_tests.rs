use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::*;

const PROBE: &str = r#"export default {
  description: "A neutral probe device.",
  instructions: "Look before you poke.",
  tools: {
    look: {
      description: "Asks the probe to look.",
      input: { type: "object" },
      run: (input, ctx) => ctx.device.call({ tool: "look", input }),
      sites: (input) => [input.site || null],
    },
    show: { run: () => ({ content: [{ type: "image", data: "AA==", mimeType: "image/png" }] }) },
    keep: { run: (input, ctx) => { ctx.device.remember("seen", input.value); return ctx.device.recall("seen"); } },
    pick: { run: (input, ctx) => JSON.stringify([ctx.device.list().length, ctx.device.choose("p1").deviceId, ctx.device.pair().name]) },
    files: { run: (input, ctx) => JSON.stringify([ctx.device.upload(input.paths)[0], ctx.device.save({ name: "a.gif", base64: "R0lG" }), ctx.device.sites()]) },
    think: { run: (input, ctx) => ctx.llm({ system: "s", prompt: "p" }) },
  },
};
"#;

#[derive(Debug, Default)]
struct Fake {
    asked: Mutex<Vec<(String, String, Value)>>,
    kept: Mutex<Value>,
}

impl DeviceRelay for Fake {
    fn call(&self, session: &str, kind: &str, message: Value) -> Result<Value, String> {
        self.asked.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((
            session.to_owned(),
            kind.to_owned(),
            message.clone(),
        ));
        Ok(json!(format!("looked at {}", message["input"]["at"].as_str().unwrap_or_default())))
    }
    fn list(&self, _: &str, _: &str) -> Vec<Value> {
        vec![json!({ "deviceId": "p1", "inUse": true })]
    }
    fn choose(&self, _: &str, _: &str, device: &str) -> Result<Value, String> {
        Ok(json!({ "deviceId": device, "name": "Probe" }))
    }
    fn pair(&self, _: &str, _: &str) -> Result<Value, String> {
        Ok(json!({ "deviceId": "p1", "name": "Desk" }))
    }
    fn upload(&self, paths: &[String], roots: &[PathBuf]) -> Result<Value, String> {
        Ok(json!([{ "path": paths.first(), "roots": roots.len() }]))
    }
    fn save(&self, name: &str, base64: &str) -> Result<String, String> {
        Ok(format!("/files/{name}:{base64}"))
    }
    fn remember(&self, _: &str, _: &str, value: Value) {
        *self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = value;
    }
    fn recall(&self, _: &str, _: &str) -> Value {
        self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
    fn shared(&self) -> Vec<PathBuf> {
        vec![PathBuf::from("/shared")]
    }
}

fn linked() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("root");
    std::fs::create_dir_all(root.path().join("devices")).expect("devices");
    std::fs::write(root.path().join("devices/probe.ts"), PROBE).expect("probe");
    std::fs::write(root.path().join("devices/notes.md"), "not a device").expect("notes");
    assert_eq!(content::use_links(vec![root.path().to_path_buf()]), Ok(()), "one link set per test process");
    root
}

fn call(server: &LocalMcp, tool: &str, arguments: Value) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": arguments } });
    server.endpoint.handle(&message).expect("answer")["result"].clone()
}

fn said(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn a_linked_device_declaration_becomes_a_server_that_reaches_the_relay() {
    let _root = linked();
    assert_eq!(declared(), [Declared { kind: "probe".into(), path: "devices/probe.ts".into() }]);
    let fake = Arc::new(Fake::default());
    let relay: Arc<dyn DeviceRelay> = fake.clone();
    let reach = Reach { session: "conversation".into(), roots: vec![], cwd: PathBuf::from("/repo"), ask: None };
    let server = super::server(&relay, &declared()[0], &reach).expect("the probe server");
    assert_eq!(server.name, domain::devices::server_name("probe"));
    assert!(domain::devices::is_device(&server.name));
    let hello = server.endpoint.handle(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize" })).expect("hello");
    assert_eq!(hello["result"]["instructions"], "Look before you poke.");
    assert_eq!(said(&call(&server, "look", json!({ "at": "the sky" }))), "looked at the sky");
    let asked = fake.asked.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    assert_eq!(asked[0].0, "conversation");
    assert_eq!(asked[0].1, "probe");
    assert_eq!(asked[0].2["tool"], "look");
    assert_eq!(server.endpoint.sites("look", &json!({ "site": "a.dev" })), Some(vec![Some("a.dev".to_owned())]));
    assert_eq!(server.endpoint.sites("look", &json!({})), Some(vec![None]));
    assert_eq!(server.endpoint.sites("show", &json!({})), None);
    assert_eq!(call(&server, "show", json!({}))["content"][0]["type"], "image");
    assert_eq!(said(&call(&server, "keep", json!({ "value": "kept" }))), "kept");
}

#[test]
fn a_device_tool_reaches_every_host_function_and_finds_no_model_without_a_key() {
    let _root = linked();
    let relay: Arc<dyn DeviceRelay> = Arc::new(Fake::default());
    let reach =
        Reach { session: "s".into(), roots: vec![PathBuf::from("/repo")], cwd: PathBuf::from("/repo"), ask: None };
    let device = Declared { kind: "probe".into(), path: "devices/probe.ts".into() };
    let server = super::server(&relay, &device, &reach).expect("server");
    assert_eq!(said(&call(&server, "pick", json!({}))), r#"[1,"p1","Desk"]"#);
    let files: Value =
        serde_json::from_str(&said(&call(&server, "files", json!({ "paths": ["/repo/a.txt"] })))).expect("json");
    assert_eq!(files[0], json!({ "path": "/repo/a.txt", "roots": 1 }));
    assert_eq!(files[1], "/files/a.gif:R0lG");
    assert!(files[2].is_array());
    let thought = call(&server, "think", json!({}));
    assert_eq!(thought["isError"], true);
    assert!(said(&thought).contains("no model"));
    let asking = Reach { ask: Some(Arc::new(|system: &str, prompt: &str| Some(format!("{system}{prompt}")))), ..reach };
    let server = super::server(&relay, &device, &asking).expect("server");
    assert_eq!(said(&call(&server, "think", json!({}))), "sp");
}

