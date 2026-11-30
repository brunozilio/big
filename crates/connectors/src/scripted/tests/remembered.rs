use std::sync::Arc;

use serde_json::json;

use super::{creds, installed};
use crate::http::FakeHttp;
use crate::provider::Provider;

const COUNTER: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
export function provider() {
  return { schema_version: 2, name: "Counter", capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [read("notes.count", object([]), object([["count", "integer"]]), looks())] };
}
export function call({ action }, ctx) {
  const count = Number(ctx.memory.get({ name: "counter" }) ?? 0) + 1;
  ctx.memory.set({ name: "counter", value: count });
  return { count };
}
"#;

#[tokio::test]
async fn a_connector_keeps_what_it_recorded_between_calls() {
    crate::memory::install(Arc::new(crate::memory::MemoryValues::default()));
    let (_folder, counter) = installed("counter", COUNTER);
    let counter = counter.unwrap_or_else(|error| panic!("{error}"));
    let http = FakeHttp::new();
    for expected in 1..3 {
        let counted = counter.call(&http, &creds("t", json!({})), "notes.count", &json!({}), "k").await;
        assert_eq!(counted.map(|value| value["count"].clone()), Ok(json!(expected)));
    }
}
