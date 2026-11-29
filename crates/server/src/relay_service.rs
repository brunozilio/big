use std::path::PathBuf;
use std::sync::Arc;

use connectors::device::ConnectorDevices;
use device_relay::{DeviceInfo, Hub, Kind, Resolved, Settings};
use domain::devices::DeviceRelay;
use serde_json::{Value, json};
use store::Store;

pub const CONNECTOR_PREFIX: &str = "connector:";

pub fn session_of(connection: &str) -> String {
    format!("{CONNECTOR_PREFIX}{connection}")
}

#[derive(Debug, Clone)]
pub struct Relayed {
    hub: Hub,
    settings: Settings,
    shared: Vec<PathBuf>,
}

impl Relayed {
    pub fn new(hub: Hub, settings: Settings, attachments: PathBuf) -> Self {
        let shared = vec![attachments, settings.files.clone()];
        Self { hub, settings, shared }
    }

    fn device(&self, session: &str, kind: &str) -> Result<String, String> {
        match self.hub.resolve(session, Kind::Of(kind)) {
            Resolved::Device(device) => Ok(device),
            Resolved::NoneConnected => Err(device_relay::none_connected(kind)),
            Resolved::Several(devices) => Err(device_relay::several(kind, &devices)),
        }
    }

    fn ask(&self, device: &str, session: &str, message: Value) -> Result<Value, String> {
        let mut message = if message.is_object() { message } else { json!({ "input": message }) };
        message["type"] = json!("call");
        message["session"] = json!(session);
        self.hub.call(device, message, self.settings.call)
    }
}

fn shown(info: &DeviceInfo, in_use: bool) -> Value {
    json!({
        "deviceId": info.device_id,
        "name": info.name,
        "platform": info.platform,
        "version": info.version,
        "inUse": in_use,
        "local": same_os(&info.platform),
    })
}

fn same_os(platform: &str) -> bool {
    let platform = platform.to_ascii_lowercase();
    match std::env::consts::OS {
        "macos" => platform.contains("mac"),
        "windows" => platform.contains("win"),
        "linux" => platform.contains("linux") || platform.contains("cros"),
        other => platform.contains(other),
    }
}

impl DeviceRelay for Relayed {
    fn call(&self, session: &str, kind: &str, message: Value) -> Result<Value, String> {
        let device = self.device(session, kind)?;
        self.ask(&device, session, message)
    }

    fn list(&self, session: &str, kind: &str) -> Vec<Value> {
        let chosen = self.hub.chosen(session, Kind::Of(kind));
        let devices = self.hub.visible(session, Kind::Of(kind));
        let only = devices.len() == 1;
        devices
            .iter()
            .map(|info| shown(info, chosen.as_deref() == Some(info.device_id.as_str()) || (only && chosen.is_none())))
            .collect()
    }

    fn choose(&self, session: &str, kind: &str, device: &str) -> Result<Value, String> {
        let device = device.trim();
        if !self.hub.choose(session, Kind::Of(kind), device) {
            return Err(format!("No connected {kind} device has the id \"{device}\"."));
        }
        let found = self.hub.devices().into_iter().find(|info| info.device_id == device);
        Ok(json!({ "deviceId": device, "name": found.map(|info| info.name).unwrap_or_default() }))
    }

    fn pair(&self, session: &str, kind: &str) -> Result<Value, String> {
        let paired = self.hub.pair(session, Kind::Of(kind), self.settings.pairing)?;
        Ok(json!({ "deviceId": paired.device_id, "name": paired.name }))
    }

    fn upload(&self, paths: &[String], roots: &[PathBuf]) -> Result<Value, String> {
        device_relay::upload(paths, roots, self.settings.upload_limit)
    }

    fn save(&self, name: &str, base64: &str) -> Result<String, String> {
        device_relay::save(&self.settings.files, name, base64).map(|path| path.display().to_string())
    }

    fn remember(&self, kind: &str, key: &str, value: Value) {
        self.hub.remember(kind, key, value);
    }

    fn recall(&self, kind: &str, key: &str) -> Value {
        self.hub.recall(kind, key)
    }

    fn shared(&self) -> Vec<PathBuf> {
        self.shared.clone()
    }
}

#[derive(Debug)]
pub struct ForConnectors {
    relayed: Relayed,
    store: Arc<Store>,
}

impl ForConnectors {
    pub fn new(relayed: Relayed, store: Arc<Store>) -> Self {
        Self { relayed, store }
    }

    fn device(&self, connection: &str, kind: &str) -> Result<String, String> {
        let session = session_of(connection);
        let record = self.store.connection(connection).map_err(|error| error.to_string())?;
        let chosen = record.and_then(|record| record.settings["device"].as_str().map(str::to_owned));
        let Some(device) = chosen else { return self.relayed.device(&session, kind) };
        let wanted = if kind.is_empty() { Kind::Any } else { Kind::Of(kind) };
        if self.relayed.hub.visible(&session, wanted).iter().any(|info| info.device_id == device) {
            return Ok(device);
        }
        Err("The device chosen for this connection is not connected. Connect it, or change the connection's device."
            .to_owned())
    }
}

impl ConnectorDevices for ForConnectors {
    fn call(&self, connection: &str, kind: &str, message: Value) -> Result<Value, String> {
        let device = self.device(connection, kind)?;
        self.relayed.ask(&device, &session_of(connection), message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(device: &str) -> DeviceInfo {
        DeviceInfo {
            device_id: device.into(),
            kind: "probe".into(),
            name: format!("Probe {device}"),
            platform: "test".into(),
            version: "1".into(),
            offers: Vec::new(),
        }
    }

    fn relayed(hub: &Hub) -> Relayed {
        let data = std::env::temp_dir();
        Relayed::new(hub.clone(), Settings::configured(&data), data.join("attachments"))
    }

    #[test]
    fn the_list_marks_the_only_or_the_chosen_device_in_use() {
        let hub = Hub::new();
        let (a, _ra) = tokio::sync::mpsc::unbounded_channel();
        hub.link(probe("a"), None, a);
        let relay = relayed(&hub);
        assert_eq!(relay.list("s", "probe")[0]["inUse"], true);
        let (b, _rb) = tokio::sync::mpsc::unbounded_channel();
        hub.link(probe("b"), None, b);
        assert!(relay.list("s", "probe").iter().all(|device| device["inUse"] == false));
        assert!(relay.call("s", "probe", json!({})).is_err_and(|error| error.contains("Several probe devices")));
        assert_eq!(relay.choose("s", "probe", "b").map(|chosen| chosen["name"].clone()), Ok(json!("Probe b")));
        assert!(relay.choose("s", "probe", "zz").is_err());
        let used: Vec<bool> = relay.list("s", "probe").iter().map(|device| device["inUse"] == true).collect();
        assert_eq!(used, [false, true]);
        assert!(relay.call("s", "other", json!({})).is_err_and(|error| error.contains("No other device")));
        assert_eq!(session_of("c1"), "connector:c1");
    }

    #[test]
    fn a_call_reaches_the_device_with_its_session_and_comes_back_with_the_answer() {
        let hub = Hub::new();
        let (outbox, mut inbox) = tokio::sync::mpsc::unbounded_channel();
        hub.link(probe("a"), None, outbox);
        let answering = hub.clone();
        let worker = std::thread::spawn(move || {
            let sent: Value = serde_json::from_str(&inbox.blocking_recv().unwrap_or_default()).unwrap_or_default();
            let echoed =
                json!({ "type": "result", "id": sent["id"], "result": [sent["type"], sent["session"], sent["tool"]] });
            device_relay::reply(&answering, "a", &echoed.to_string());
        });
        let answer = relayed(&hub).call("s1", "probe", json!({ "tool": "look" }));
        worker.join().unwrap_or_default();
        assert_eq!(answer, Ok(json!(["call", "s1", "look"])));
    }
}
