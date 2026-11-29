use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub device_id: String,
    pub kind: String,
    pub name: String,
    pub platform: String,
    pub version: String,
    pub offers: Vec<String>,
}

impl DeviceInfo {
    pub fn offers(&self, what: &str) -> bool {
        self.offers.iter().any(|offered| offered == what)
    }
}

#[derive(Debug)]
struct Linked {
    connection: u64,
    info: DeviceInfo,
    owner: Option<String>,
    outbox: UnboundedSender<String>,
}

type Pairing = (Sender<(String, String)>, Vec<String>);

pub type OwnerOf = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Clone)]
struct Scope(OwnerOf);

impl std::fmt::Debug for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scope")
    }
}

#[derive(Debug)]
struct Pending {
    connection: u64,
    reply: Sender<Result<Value, String>>,
}

#[derive(Debug, Default)]
struct State {
    next: u64,
    devices: Vec<Linked>,
    pending: HashMap<u64, Pending>,
    chosen: HashMap<(String, String), String>,
    pairing: HashMap<u64, Pairing>,
    captured: HashMap<String, Value>,
    kept: HashMap<(String, String), Value>,
    scope: Option<Scope>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    Device(String),
    NoneConnected,
    Several(Vec<DeviceInfo>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind<'a> {
    Any,
    Of(&'a str),
    Offering(&'a str),
}

#[derive(Debug, Clone)]
enum Wanted {
    Any,
    Of(String),
    Offering(String),
}

impl Wanted {
    fn fits(&self, info: &DeviceInfo) -> bool {
        match self {
            Self::Any => true,
            Self::Of(kind) => info.kind == *kind,
            Self::Offering(what) => info.offers(what),
        }
    }
}

impl Kind<'_> {
    fn owned(self) -> Wanted {
        match self {
            Self::Any => Wanted::Any,
            Self::Of(kind) => Wanted::Of(kind.to_owned()),
            Self::Offering(what) => Wanted::Offering(what.to_owned()),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Of(kind) => kind.to_owned(),
            Self::Any | Self::Offering(_) => String::new(),
        }
    }

    fn key(self) -> String {
        match self {
            Self::Any => String::new(),
            Self::Of(kind) => kind.to_owned(),
            Self::Offering(what) => format!("+{what}"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Hub(Arc<Mutex<State>>);

pub const DISCONNECTED: &str = "The device disconnected before it answered. Check that it is still open and connected, then try again.";

pub fn none_connected(kind: &str) -> String {
    let what = if kind.is_empty() { "device".to_owned() } else { format!("{kind} device") };
    format!("No {what} is connected. Ask the user to connect one in Settings, Devices, then try again.")
}

pub fn several(kind: &str, devices: &[DeviceInfo]) -> String {
    let listed: Vec<String> =
        devices.iter().map(|device| format!("- {} ({}, {})", device.name, device.device_id, device.platform)).collect();
    let what = if kind.is_empty() { "devices".to_owned() } else { format!("{kind} devices") };
    format!(
        "Several {what} are connected and none is selected for this session:\n{}\nAsk the user which one to use, then select it by its device id.",
        listed.join("\n")
    )
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn link(&self, info: DeviceInfo, owner: Option<String>, outbox: UnboundedSender<String>) -> u64 {
        let mut state = self.state();
        state.next += 1;
        let connection = state.next;
        let device = info.device_id.clone();
        let stale: Vec<u64> = state
            .devices
            .iter()
            .filter(|linked| linked.info.device_id == device)
            .map(|linked| linked.connection)
            .collect();
        state.devices.retain(|linked| linked.info.device_id != device);
        state.devices.push(Linked { connection, info, owner, outbox });
        drop(state);
        for old in stale {
            self.fail_pending(old);
        }
        connection
    }

    pub fn scoped(&self, owner_of: OwnerOf) {
        self.state().scope = Some(Scope(owner_of));
    }

    fn sees(state: &State, session: &str, kind: Kind<'_>) -> impl Fn(&Linked) -> bool + use<> {
        let wanted = state.scope.as_ref().map(|scope| (scope.0)(session));
        let kind = kind.owned();
        move |linked| {
            let owned = match &wanted {
                None => true,
                Some(owner) => owner.is_some() && linked.owner == *owner,
            };
            owned && kind.fits(&linked.info)
        }
    }

    pub fn visible(&self, session: &str, kind: Kind<'_>) -> Vec<DeviceInfo> {
        let state = self.state();
        let sees = Self::sees(&state, session, kind);
        state.devices.iter().filter(|linked| sees(linked)).map(|linked| linked.info.clone()).collect()
    }

    pub fn owned_by(&self, owner: &str) -> Vec<DeviceInfo> {
        let state = self.state();
        state
            .devices
            .iter()
            .filter(|linked| linked.owner.as_deref() == Some(owner))
            .map(|linked| linked.info.clone())
            .collect()
    }

    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.state().devices.iter().map(|linked| linked.info.clone()).collect()
    }

    pub fn unlink_device(&self, owner: &str, device: &str) {
        let gone: Vec<u64> = self
            .state()
            .devices
            .iter()
            .filter(|linked| linked.owner.as_deref() == Some(owner) && linked.info.device_id == device)
            .map(|linked| linked.connection)
            .collect();
        for connection in gone {
            self.unlink(connection);
        }
    }

    pub fn unlink(&self, connection: u64) {
        self.state().devices.retain(|linked| linked.connection != connection);
        self.fail_pending(connection);
    }

    fn fail_pending(&self, connection: u64) {
        let mut state = self.state();
        let gone: Vec<u64> =
            state.pending.iter().filter(|(_, pending)| pending.connection == connection).map(|(id, _)| *id).collect();
        for id in gone {
            if let Some(pending) = state.pending.remove(&id) {
                let _ = pending.reply.send(Err(DISCONNECTED.to_owned()));
            }
        }
    }

    pub fn rename(&self, device: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let mut state = self.state();
        if let Some(linked) = state.devices.iter_mut().find(|linked| linked.info.device_id == device) {
            name.clone_into(&mut linked.info.name);
        }
    }

    pub fn choose(&self, session: &str, kind: Kind<'_>, device: &str) -> bool {
        let mut state = self.state();
        let sees = Self::sees(&state, session, kind);
        let known = state.devices.iter().any(|linked| sees(linked) && linked.info.device_id == device);
        if known {
            state.chosen.insert((session.to_owned(), kind.key()), device.to_owned());
        }
        known
    }

    pub fn chosen(&self, session: &str, kind: Kind<'_>) -> Option<String> {
        let state = self.state();
        let device = state.chosen.get(&(session.to_owned(), kind.key()))?;
        let sees = Self::sees(&state, session, kind);
        state.devices.iter().any(|linked| sees(linked) && &linked.info.device_id == device).then(|| device.clone())
    }

    pub fn resolve(&self, session: &str, kind: Kind<'_>) -> Resolved {
        if let Some(device) = self.chosen(session, kind) {
            return Resolved::Device(device);
        }
        let devices = self.visible(session, kind);
        match devices.as_slice() {
            [] => Resolved::NoneConnected,
            [only] => Resolved::Device(only.device_id.clone()),
            _ => Resolved::Several(devices),
        }
    }

    pub fn answer(&self, device: &str, id: u64, result: Result<Value, String>) {
        let mut state = self.state();
        let Some(pending) = state.pending.get(&id) else { return };
        let asked = pending.connection;
        if !state.devices.iter().any(|linked| linked.connection == asked && linked.info.device_id == device) {
            return;
        }
        if let Some(pending) = state.pending.remove(&id) {
            let _ = pending.reply.send(result);
        }
    }

    pub fn call(&self, device: &str, message: Value, wait: Duration) -> Result<Value, String> {
        let (id, receiver) = self.send(device, message)?;
        let answer = receiver.recv_timeout(wait);
        self.state().pending.remove(&id);
        match answer {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                Err(format!("The device did not answer within {} seconds.", wait.as_secs()))
            }
            Err(RecvTimeoutError::Disconnected) => Err(DISCONNECTED.to_owned()),
        }
    }

    fn send(&self, device: &str, mut message: Value) -> Result<(u64, Receiver<Result<Value, String>>), String> {
        let mut state = self.state();
        let Some(linked) = state.devices.iter().find(|linked| linked.info.device_id == device) else {
            return Err(DISCONNECTED.to_owned());
        };
        let (connection, outbox) = (linked.connection, linked.outbox.clone());
        state.next += 1;
        let id = state.next;
        let (reply, receiver) = channel();
        state.pending.insert(id, Pending { connection, reply });
        drop(state);
        message["id"] = json!(id);
        if outbox.send(message.to_string()).is_err() {
            self.state().pending.remove(&id);
            return Err(DISCONNECTED.to_owned());
        }
        Ok((id, receiver))
    }

    pub fn push(&self, device: &str, message: &Value) -> bool {
        let state = self.state();
        let Some(linked) = state.devices.iter().find(|linked| linked.info.device_id == device) else { return false };
        linked.outbox.send(message.to_string()).is_ok()
    }

    pub fn pair(&self, session: &str, kind: Kind<'_>, wait: Duration) -> Result<DeviceInfo, String> {
        let (sender, receiver) = channel();
        let (id, outboxes) = {
            let mut state = self.state();
            state.next += 1;
            let id = state.next;
            let sees = Self::sees(&state, session, kind);
            let asked: Vec<&Linked> = state.devices.iter().filter(|linked| sees(linked)).collect();
            let devices = asked.iter().map(|linked| linked.info.device_id.clone()).collect();
            let outboxes = asked.iter().map(|linked| linked.outbox.clone()).collect::<Vec<_>>();
            state.pairing.insert(id, (sender, devices));
            (id, outboxes)
        };
        if outboxes.is_empty() {
            self.state().pairing.remove(&id);
            return Err(none_connected(&kind.label()));
        }
        let request = json!({ "type": "pair", "id": id }).to_string();
        for outbox in &outboxes {
            let _ = outbox.send(request.clone());
        }
        let answer = receiver.recv_timeout(wait);
        let ended = json!({ "type": "pair_ended", "id": id }).to_string();
        self.state().pairing.remove(&id);
        for outbox in &outboxes {
            let _ = outbox.send(ended.clone());
        }
        let (device, name) = answer
            .map_err(|_| format!("Nobody accepted on a device within {} seconds. Ask the user which device to use.", wait.as_secs()))?;
        self.rename(&device, &name);
        self.choose(session, kind, &device);
        self.devices().into_iter().find(|info| info.device_id == device).ok_or_else(|| DISCONNECTED.to_owned())
    }

    pub fn paired(&self, id: u64, device: &str, name: &str) {
        let mut state = self.state();
        if !state.pairing.get(&id).is_some_and(|(_, asked)| asked.iter().any(|known| known == device)) {
            return;
        }
        if let Some((sender, _)) = state.pairing.remove(&id) {
            let _ = sender.send((device.to_owned(), name.to_owned()));
        }
    }

    pub fn captured(&self, flow: &str, found: Value) {
        self.state().captured.insert(flow.to_owned(), found);
    }

    pub fn take_captured(&self, flow: &str) -> Option<Value> {
        self.state().captured.remove(flow)
    }

    pub fn remember(&self, kind: &str, key: &str, value: Value) {
        let mut state = self.state();
        let slot = (kind.to_owned(), key.to_owned());
        if value.is_null() {
            state.kept.remove(&slot);
        } else {
            state.kept.insert(slot, value);
        }
    }

    pub fn recall(&self, kind: &str, key: &str) -> Value {
        self.state().kept.get(&(kind.to_owned(), key.to_owned())).cloned().unwrap_or(Value::Null)
    }
}

#[cfg(test)]
#[path = "hub_tests.rs"]
mod tests;
