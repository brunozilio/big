use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

use super::{creds, installed};
use crate::error::ErrorClass;
use crate::http::FakeHttp;
use crate::provider::Provider;

const ASKING: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
import { ActionError } from "sdk/connectors/index.ts";
import { close, eventStream, open, receive, send } from "sdk/connectors/socket.ts";
export function provider() {
  return { schema_version: 2, name: "Asking", capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [read("notes.ask", object([["question", "string"]]), object([["answer", "string"]]), looks())] };
}
export function call({ args, creds }, ctx) {
  const socket = open(ctx, creds.token, { origin: "file://" });
  let answer = "";
  try {
    send(ctx, socket, [{ binary: args.question }]);
    for (;;) {
      const { headers, payload } = eventStream(ctx, receive(ctx, socket, 2000).base64);
      if (headers[":message-type"] === "error") throw new ActionError("rate_limited", payload, 60_000);
      if (payload === "") return { answer };
      answer += payload;
    }
  } finally {
    close(ctx, socket);
  }
}
"#;

fn framed(kind: &str, payload: &str) -> Vec<u8> {
    let mut headers = Vec::new();
    for (name, value) in [(":event-type", "said"), (":message-type", kind)] {
        headers.push(u8::try_from(name.len()).unwrap_or_default());
        headers.extend_from_slice(name.as_bytes());
        headers.push(7);
        headers.extend_from_slice(&u16::try_from(value.len()).unwrap_or_default().to_be_bytes());
        headers.extend_from_slice(value.as_bytes());
    }
    let total = 12 + headers.len() + payload.len() + 4;
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(total).unwrap_or_default().to_be_bytes());
    out.extend_from_slice(&u32::try_from(headers.len()).unwrap_or_default().to_be_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&headers);
    out.extend_from_slice(payload.as_bytes());
    out.extend_from_slice(&[0; 4]);
    out
}

#[allow(clippy::result_large_err)]
async fn answering(
    events: Vec<(&'static str, &'static str)>,
) -> (String, tokio::task::JoinHandle<(String, Option<Message>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap_or_else(|error| panic!("{error}"));
    let address = listener.local_addr().unwrap_or_else(|error| panic!("{error}"));
    let served = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap_or_else(|error| panic!("{error}"));
        let mut opened = String::new();
        let callback = |request: &tokio_tungstenite::tungstenite::handshake::server::Request, response| {
            let origin = request.headers().get("origin").and_then(|value| value.to_str().ok()).unwrap_or("");
            opened = format!("{origin} {}", request.uri());
            Ok(response)
        };
        let mut socket =
            tokio_tungstenite::accept_hdr_async(stream, callback).await.unwrap_or_else(|error| panic!("{error}"));
        let heard = socket.next().await.and_then(Result::ok);
        for (kind, payload) in events {
            let _ = socket.send(Message::Binary(framed(kind, payload).into())).await;
        }
        (opened, heard)
    });
    (format!("ws://{address}/chat"), served)
}

async fn asked(address: &str) -> Result<serde_json::Value, crate::error::ActionError> {
    let (_folder, provider) = installed("asking", ASKING);
    let provider = provider.unwrap_or_else(|error| panic!("{error}"));
    let question = json!({ "question": "When?" });
    provider.call(&FakeHttp::new(), &creds(address, json!({})), "notes.ask", &question, "k").await
}

#[tokio::test]
async fn a_connector_asks_over_a_socket_and_reads_the_event_stream_back() {
    let (address, served) = answering(vec![("event", "On "), ("event", "Friday."), ("event", "")]).await;
    assert_eq!(asked(&address).await, Ok(json!({ "answer": "On Friday." })));
    let (opened, heard) = served.await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(opened, "file:// /chat");
    assert_eq!(heard, Some(Message::Binary("When?".into())));
}

#[tokio::test]
async fn an_error_thrown_while_the_socket_is_open_keeps_its_class() {
    let (address, _served) = answering(vec![("error", "out of credits")]).await;
    let refused = asked(&address).await;
    assert!(matches!(refused, Err(ref error) if matches!(error.class, ErrorClass::RateLimited { .. })), "{refused:?}");
}
