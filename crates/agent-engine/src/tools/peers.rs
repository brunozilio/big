use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use platform::sync::Locked;

use domain::inbox::Notice;
use domain::tenancy::Owner;
use serde_json::Value;

use super::{Outcome, Tool, Workspace};
use crate::model::ToolSpec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub client: u64,
    pub name: String,
    pub cwd: PathBuf,
    owner: String,
    circle: Vec<String>,
}

impl Peer {
    fn reaches(&self, other: &Peer) -> bool {
        let shared = matches!(Owner::parse(&other.owner), Some(Owner::Service(_)));
        self.client == other.client
            || self.owner == other.owner
            || self.circle.contains(&other.owner)
            || (shared && other.circle.iter().any(|key| self.circle.contains(key)))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Joining<'a> {
    pub cwd: &'a Path,
    pub owner: Option<&'a str>,
    pub circle: &'a [String],
}

impl<'a> Joining<'a> {
    pub fn of(request: &'a domain::PromptRequest) -> Self {
        Self { cwd: &request.session.cwd, owner: request.host.owner.as_deref(), circle: &request.host.circle }
    }
}

#[derive(Default)]
struct Open {
    peers: BTreeMap<u64, Peer>,
    answerable: HashSet<(u64, u64)>,
    exchanged: HashMap<(u64, u64), usize>,
}

impl Open {
    fn visible(&self, client: u64) -> Vec<&Peer> {
        let Some(me) = self.peers.get(&client) else { return Vec::new() };
        let seen = |peer: &&Peer| me.reaches(peer) || self.answerable.contains(&(client, peer.client));
        self.peers.values().filter(seen).collect()
    }

    fn counted(&mut self, from: u64, to: u64, most: usize) -> Result<(), PeerError> {
        let sent = self.exchanged.entry((from.min(to), from.max(to))).or_default();
        if *sent >= most {
            return Err(PeerError::TooMany { most });
        }
        *sent += 1;
        self.answerable.insert((to, from));
        Ok(())
    }
}

fn lock() -> std::sync::MutexGuard<'static, Open> {
    static ALL: OnceLock<Mutex<Open>> = OnceLock::new();
    ALL.get_or_init(Mutex::default).locked()
}

pub fn register(client: u64, joining: &Joining<'_>) -> String {
    let mut open = lock();
    let owner = joining.owner.unwrap_or(domain::principal::LOCAL_USER).to_owned();
    let (cwd, circle) = (joining.cwd.to_path_buf(), joining.circle.to_vec());
    if let Some(peer) = open.peers.get_mut(&client) {
        (peer.cwd, peer.owner, peer.circle) = (cwd, owner, circle);
        return peer.name.clone();
    }
    let folder = cwd.file_name().map_or_else(|| "session".to_owned(), |name| name.to_string_lossy().into_owned());
    let folder: String = folder.chars().filter(|c| c.is_alphanumeric() || "-_.".contains(*c)).collect();
    let name = format!("{}-{client}", if folder.is_empty() { "session" } else { &folder });
    open.peers.insert(client, Peer { client, name: name.clone(), cwd, owner, circle });
    name
}

pub fn leave(client: u64) {
    lock().peers.remove(&client);
}

pub fn forget(client: u64) {
    let mut open = lock();
    open.peers.remove(&client);
    open.answerable.retain(|(one, other)| *one != client && *other != client);
    open.exchanged.retain(|(one, other), _| *one != client && *other != client);
}

pub fn heard_from_user(client: u64) {
    lock().exchanged.retain(|(one, other), _| *one != client && *other != client);
}

pub fn visible(client: u64) -> Vec<Peer> {
    lock().visible(client).into_iter().cloned().collect()
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PeerError {
    #[error("No session {to}. Open now: {}", if open.is_empty() { "none".to_owned() } else { open.join(", ") })]
    NoSuchSession { to: String, open: Vec<String> },
    #[error("That is this session.")]
    ThisSession,
    #[error(
        "These two sessions already exchanged {most} messages since the user last wrote. Stop messaging it and \
         tell the user what is still open."
    )]
    TooMany { most: usize },
}

pub fn send(client: u64, to: &str, message: &str) -> Result<String, PeerError> {
    sent_within(client, to, message, crate::limits::session_messages())
}

fn sent_within(client: u64, to: &str, message: &str, most: usize) -> Result<String, PeerError> {
    let mut open = lock();
    let sessions = open.visible(client);
    let from = sessions.iter().find(|peer| peer.client == client).map(|peer| peer.name.clone());
    let target = sessions.iter().find(|peer| peer.name == to).map(|peer| (peer.client, peer.name.clone()));
    let (Some(from), Some((target, name))) = (from, target) else {
        let others = sessions.iter().filter(|peer| peer.client != client).map(|peer| peer.name.clone()).collect();
        return Err(PeerError::NoSuchSession { to: to.to_owned(), open: others });
    };
    if target == client {
        return Err(PeerError::ThisSession);
    }
    open.counted(client, target, most)?;
    super::inbox::push(target, Notice::new(format!("{}{from}", domain::inbox::SESSION_SOURCE), message));
    Ok(name)
}

#[derive(Debug)]
pub struct SessionMessage;

impl Tool for SessionMessage {
    fn spec(&self) -> ToolSpec {
        crate::tools::declared(super::names::SEND_MESSAGE, &Value::Null)
    }

    fn effects(&self, input: &Value, _workspace: &Workspace) -> Vec<super::Effect> {
        vec![super::Effect::Session { to: input["to"].as_str().unwrap_or_default().trim().to_owned() }]
    }

    fn summary(&self, input: &Value) -> String {
        format!("to session {}", input["to"].as_str().unwrap_or_default())
    }

    fn run(&self, input: &Value, workspace: &Workspace) -> Outcome {
        let (to, message) = (input["to"].as_str().unwrap_or_default(), input["message"].as_str().unwrap_or_default());
        if message.trim().is_empty() {
            return Outcome::error("Missing required parameter `message`.");
        }
        match send(workspace.credentials.client, to.trim(), message) {
            Ok(name) => Outcome::ok(format!("Sent to session {name}; its answer, if any, reaches you as an event.")),
            Err(error) => Outcome::error(error.to_string()),
        }
    }
}

#[cfg(test)]
#[path = "peers_tests.rs"]
mod tests;
