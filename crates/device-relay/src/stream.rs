use std::time::Duration;

use futures_util::Stream;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::JoinHandle;

use crate::hub::{DeviceInfo, Hub};

pub const KEEP_ALIVE: Duration = Duration::from_secs(20);
const LONGEST_FIELD: usize = 100;

pub fn hello(device: &str, kind: &str, sent: &Value, kept_name: &str) -> Option<DeviceInfo> {
    let field =
        |name: &str| sent[name].as_str().unwrap_or_default().trim().chars().take(LONGEST_FIELD).collect::<String>();
    let device_id = device.trim().to_owned();
    let kind = if kind.trim().is_empty() { field("kind") } else { kind.trim().to_owned() };
    if device_id.is_empty() || kind.is_empty() {
        return None;
    }
    let name = Some(field("name")).filter(|name| !name.is_empty()).unwrap_or_else(|| kept_name.to_owned());
    let offers =
        field("offers").split(',').map(str::trim).filter(|offer| !offer.is_empty()).map(str::to_owned).collect();
    Some(DeviceInfo { device_id, kind, name, platform: field("platform"), version: field("version"), offers })
}

struct Open {
    hub: Hub,
    connection: u64,
    inbox: UnboundedReceiver<String>,
    pinger: JoinHandle<()>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.pinger.abort();
        self.hub.unlink(self.connection);
        tracing::info!(connection = self.connection, "a device stream closed");
    }
}

pub fn open(hub: &Hub, info: DeviceInfo, owner: Option<String>) -> impl Stream<Item = String> + Send + 'static {
    let (outbox, inbox) = unbounded_channel();
    let weak = outbox.downgrade();
    tracing::info!(device = %info.device_id, kind = %info.kind, name = %info.name, "a device connected");
    let connection = hub.link(info, owner, outbox);
    let pinger = tokio::spawn(async move {
        let mut every = tokio::time::interval(KEEP_ALIVE);
        let ping = json!({ "type": "ping" }).to_string();
        loop {
            every.tick().await;
            let Some(outbox) = weak.upgrade() else { break };
            if outbox.send(ping.clone()).is_err() {
                break;
            }
        }
    });
    let open = Open { hub: hub.clone(), connection, inbox, pinger };
    futures_util::stream::unfold(open, |mut open| async move {
        let next = open.inbox.recv().await?;
        Some((next, open))
    })
}

pub fn reply(hub: &Hub, device: &str, text: &str) {
    let Ok(message) = serde_json::from_str::<Value>(text) else { return };
    let id = message["id"].as_u64().unwrap_or_default();
    match message["type"].as_str().unwrap_or_default() {
        "result" => {
            let answer = match message["error"].as_str() {
                Some(error) => Err(error.to_owned()),
                None => Ok(message["result"].clone()),
            };
            hub.answer(device, id, answer);
        }
        "paired" => hub.paired(id, device, message["name"].as_str().unwrap_or_default()),
        "rename" => hub.rename(device, message["name"].as_str().unwrap_or_default()),
        "sign-in-result" => {
            if let Some(flow) = message["flow"].as_str() {
                hub.captured(
                    flow,
                    json!({ "url": message["url"], "status": message["status"], "body": message["body"] }),
                );
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Kind;
    use futures_util::StreamExt;

    fn info() -> DeviceInfo {
        hello("d1", "probe", &json!({ "platform": "test", "offers": "sign-in, other" }), "Probe")
            .unwrap_or_else(|| unreachable!())
    }

    #[test]
    fn a_hello_needs_a_device_and_a_kind_and_keeps_the_paired_name() {
        assert_eq!(hello("", "probe", &json!({}), "x"), None);
        assert_eq!(hello("d1", "", &json!({}), "x"), None);
        let found = info();
        assert_eq!((found.name.as_str(), found.kind.as_str()), ("Probe", "probe"));
        assert!(found.offers("sign-in") && found.offers("other") && !found.offers("third"));
        let named = hello("d1", "", &json!({ "kind": "probe", "name": "Desk" }), "x");
        assert_eq!(named.map(|info| info.name), Some("Desk".to_owned()));
    }

    #[tokio::test]
    async fn a_stream_carries_pushes_and_a_second_stream_of_the_same_device_ends_the_first() {
        let hub = Hub::new();
        let mut first = Box::pin(open(&hub, info(), Some("ana".into())));
        assert!(hub.push("d1", &json!({ "type": "sign-in" })));
        let pushed: Value = serde_json::from_str(&first.next().await.unwrap_or_default()).unwrap_or_default();
        assert_eq!(pushed["type"], "sign-in");
        assert_eq!(hub.owned_by("ana").len(), 1);
        let second = Box::pin(open(&hub, info(), Some("ana".into())));
        while let Some(left) = first.next().await {
            assert!(left.contains("ping"));
        }
        drop(first);
        assert_eq!(hub.visible("s", Kind::Of("probe")).len(), 1);
        drop(second);
        assert!(hub.owned_by("ana").is_empty());
    }

    #[test]
    fn a_reply_reaches_the_waiting_call_and_captures_are_kept_by_flow() {
        let hub = Hub::new();
        let (outbox, mut inbox) = unbounded_channel();
        hub.link(info(), None, outbox);
        let answering = hub.clone();
        let worker = std::thread::spawn(move || {
            let sent: Value = serde_json::from_str(&inbox.blocking_recv().unwrap_or_default()).unwrap_or_default();
            reply(&answering, "d1", &json!({ "type": "result", "id": sent["id"], "error": "boom" }).to_string());
        });
        let answer = hub.call("d1", json!({ "type": "call" }), Duration::from_secs(5));
        worker.join().unwrap_or_default();
        assert_eq!(answer, Err("boom".to_owned()));
        reply(&hub, "d1", &json!({ "type": "sign-in-result", "flow": "f", "status": 200 }).to_string());
        assert_eq!(hub.take_captured("f").map(|found| found["status"].clone()), Some(json!(200)));
        reply(&hub, "d1", r#"{"type":"rename","name":"Desk"}"#);
        assert_eq!(hub.devices()[0].name, "Desk");
        reply(&hub, "d1", "not json");
    }
}
