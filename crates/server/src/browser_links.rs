use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use browser::{BrowserInfo, DISCONNECTED, Elsewhere, Paired};
use serde_json::{Value, json};
use store::ServerRow;
use tokio::sync::mpsc;

use crate::peers::{Away, BROWSER, Together};
use crate::state::{Ctx, Shared};

const LINK: &str = "browser";
const ANSWERED_WITHIN: Duration = Duration::from_secs(10);
const SHOWN_WITHIN: Duration = Duration::from_secs(5);
const MOST_FRAMES: usize = 32;

type Passing = mpsc::Sender<(String, Value)>;

#[derive(Clone)]
struct Links {
    together: Arc<Together>,
    shared: Weak<Shared>,
    passing: Arc<Mutex<HashMap<String, Passing>>>,
}

fn body(info: &BrowserInfo, owner: Option<&str>) -> String {
    json!({ "info": info, "owner": owner }).to_string()
}

fn read(row: &ServerRow) -> Option<(BrowserInfo, Option<String>)> {
    let body: Value = serde_json::from_str(&row.body).ok()?;
    let info = serde_json::from_value(body["info"].clone()).ok()?;
    Some((info, body["owner"].as_str().map(str::to_owned)))
}

fn put(together: &Together, info: &BrowserInfo, owner: Option<&str>) {
    let row = ServerRow { id: info.device_id.clone(), holder: together.id.clone(), body: body(info, owner) };
    if let Err(error) = together.store.put_server_row(LINK, &row, together.lease_ms()) {
        tracing::warn!(%error, device = info.device_id, "the other servers do not know this browser is connected here");
    }
}

fn holder(together: &Together, device: &str) -> Option<String> {
    let row = together.store.server_row(LINK, device).ok().flatten()?;
    (row.holder != together.id).then_some(row.holder)
}

impl Links {
    fn asked(&self, server: &str, asked: Value, within: Duration) -> Result<Value, Away> {
        self.together.asked(server, BROWSER, asked, within + ANSWERED_WITHIN)
    }

    fn linked_servers(&self) -> Vec<String> {
        let rows = self.together.store.server_rows(LINK).unwrap_or_default();
        let mut servers: Vec<String> =
            rows.into_iter().map(|row| row.holder).filter(|holder| *holder != self.together.id).collect();
        servers.sort_unstable();
        servers.dedup();
        servers
    }

    fn passing(&self, server: &str) -> Passing {
        let mut passing = self.passing.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = passing.get(server).filter(|known| !known.is_closed()) {
            return known.clone();
        }
        let (sender, frames) = mpsc::channel(MOST_FRAMES);
        passing.insert(server.to_owned(), sender.clone());
        self.together.spawn(pass(self.clone(), server.to_owned(), frames));
        sender
    }

    fn told(&self, device: &str, message: &Value) {
        if let Some(shared) = self.shared.upgrade() {
            shared.backend.browser.tell_here(device, message);
        }
    }
}

async fn pass(links: Links, server: String, mut frames: mpsc::Receiver<(String, Value)>) {
    while let Some((device, message)) = frames.recv().await {
        let asked = json!({ "do": "screen", "device": device, "message": message });
        match links.together.call(&server, BROWSER, &asked, SHOWN_WITHIN).await {
            Ok(answer) if answer["result"] == true => {
                if message["data"].is_string() {
                    links.told(&device, &browser::screen_ack(&message));
                }
            }
            failed => {
                let key = message["session"].as_str().unwrap_or_default();
                tracing::debug!(?failed, key, "nobody shows this screen any more; it stops being sent");
                let its = links.shared.upgrade().is_some_and(|shared| shared.backend.browser.uncast(key, &server));
                if its {
                    links.told(&device, &browser::screen_stop(key));
                }
            }
        }
    }
}

fn outcome(answer: Result<Value, Away>) -> Result<Value, String> {
    match answer {
        Ok(answer) => match answer["error"].as_str() {
            Some(error) => Err(error.to_owned()),
            None => Ok(answer["result"].clone()),
        },
        Err(away) => {
            tracing::warn!(?away, "the server a browser is connected to did not answer");
            Err(DISCONNECTED.to_owned())
        }
    }
}

impl Elsewhere for Links {
    fn linked(&self, info: &BrowserInfo, owner: Option<&str>) {
        put(&self.together, info, owner);
    }

    fn unlinked(&self, device: &str) {
        if let Err(error) = self.together.store.remove_server_row(LINK, device, &self.together.id) {
            tracing::warn!(%error, device, "the other servers still see this browser as connected for a moment");
        }
    }

    fn browsers(&self) -> Vec<(BrowserInfo, Option<String>)> {
        let rows = self.together.store.server_rows(LINK).unwrap_or_else(|error| {
            tracing::warn!(%error, "the browsers of the other servers could not be read");
            Vec::new()
        });
        rows.iter().filter(|row| row.holder != self.together.id).filter_map(read).collect()
    }

    fn call(&self, device: &str, message: &Value, wait: Duration) -> Option<Result<Value, String>> {
        let server = holder(&self.together, device)?;
        let wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        let asked = json!({ "do": "call", "device": device, "message": message, "wait": wait_ms });
        Some(outcome(self.asked(&server, asked, wait)))
    }

    fn tell(&self, device: &str, message: &Value) -> bool {
        let Some(server) = holder(&self.together, device) else { return false };
        let asked = json!({ "do": "tell", "device": device, "message": message, "from": self.together.id });
        outcome(self.asked(&server, asked, Duration::ZERO)) == Ok(Value::Bool(true))
    }

    fn pair(&self, session: &str, ask: &str, wait: Duration, paired: &Paired) -> usize {
        let servers = self.linked_servers();
        for server in &servers {
            let (links, server, paired) = (self.clone(), server.clone(), paired.clone());
            let wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
            let asked = json!({ "do": "pair", "session": session, "ask": ask, "wait": wait_ms });
            std::thread::spawn(move || {
                let found = outcome(links.asked(&server, asked, wait));
                let info = found.and_then(|info| serde_json::from_value(info).map_err(|error| error.to_string()));
                let _ = paired.send(info);
            });
        }
        servers.len()
    }

    fn unpair(&self, ask: &str) {
        let (links, ask) = (self.clone(), ask.to_owned());
        std::thread::spawn(move || {
            for server in links.linked_servers() {
                let asked = json!({ "do": "unpair", "ask": ask });
                if let Err(away) = links.asked(&server, asked, Duration::ZERO) {
                    tracing::debug!(?away, server, "a browser prompt of another server ends by itself");
                }
            }
        });
    }

    fn screen(&self, server: &str, device: &str, message: &Value) {
        if self.passing(server).try_send((device.to_owned(), message.clone())).is_err() && message["data"].is_string() {
            self.told(device, &browser::screen_ack(message));
        }
    }

    fn captured(&self, flow: &str, found: &Value) -> bool {
        self.shared.upgrade().is_some_and(|shared| shared.flows.captured(flow, found))
    }

    fn take_captured(&self, flow: &str) -> Option<Value> {
        self.shared.upgrade()?.flows.take_captured(flow)
    }
}

pub fn install(ctx: &Ctx) {
    let Some(together) = ctx.backend.peers.together() else { return };
    let (together, shared) = (Arc::clone(together), Arc::downgrade(ctx));
    ctx.backend.browser.among(Arc::new(Links { together, shared, passing: Arc::default() }));
}

pub fn linked_to<'a>(ctx: &'a Shared, device: &str) -> Option<(&'a Arc<Together>, String)> {
    let together = ctx.backend.peers.together()?;
    holder(together, device).map(|server| (together, server))
}

pub fn kept(ctx: &Ctx, together: &Arc<Together>) {
    let hub = &ctx.backend.browser;
    for (info, owner) in hub.links() {
        match together.store.server_row(LINK, &info.device_id) {
            Ok(None) => put(together, &info, owner.as_deref()),
            Ok(Some(row)) if row.holder != together.id && together.stands(&row.holder) => {
                tracing::info!(device = info.device_id, "a browser connected to another server left this one");
                hub.leave(&info.device_id);
            }
            Ok(Some(row)) if row.holder != together.id => put(together, &info, owner.as_deref()),
            Ok(Some(_)) => {}
            Err(error) => tracing::warn!(%error, "the browsers connected here could not be kept"),
        }
    }
}
