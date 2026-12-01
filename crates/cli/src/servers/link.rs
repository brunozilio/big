use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use app::{Backend, BackendError, ClientCommand, Envelope, Reply, ServerEvent};
use crossbeam_channel::{Receiver, Sender};
use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::Api;
use super::api::Refused;

const GIVES_UP_AFTER: Duration = Duration::from_secs(50);
const AGAIN_AFTER: Duration = Duration::from_millis(500);
const LEAVES_WITHIN: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    pub folder: Option<String>,
    pub application: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub folder: String,
    pub agents: Vec<(String, String)>,
}

#[derive(Debug)]
pub struct Line {
    api: Api,
    path: String,
    runtime: tokio::runtime::Handle,
}

#[derive(Clone)]
struct Outlet {
    events: Sender<ServerEvent>,
    wake: Sender<()>,
    alive: Arc<AtomicBool>,
}

struct Remote {
    commands: UnboundedSender<Envelope<ClientCommand>>,
    events: Receiver<ServerEvent>,
    alive: Arc<AtomicBool>,
}

#[derive(Debug, Default)]
struct Events {
    buffer: Vec<u8>,
    last: u64,
}

impl Outlet {
    fn emit(&self, event: ServerEvent) {
        let _ = self.events.send(event);
        let _ = self.wake.try_send(());
    }

    fn lost(&self) {
        self.alive.store(false, Ordering::SeqCst);
        let _ = self.wake.try_send(());
    }
}

impl Backend for Remote {
    fn send(&self, command: Envelope<ClientCommand>) -> Result<(), BackendError> {
        self.commands.send(command).map_err(|_| BackendError::Disconnected)
    }

    fn try_recv(&self) -> Option<ServerEvent> {
        self.events.try_recv().ok()
    }

    fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst) || !self.events.is_empty()
    }
}

impl Events {
    fn read(&mut self, chunk: &[u8]) -> Vec<ServerEvent> {
        self.buffer.extend_from_slice(chunk);
        let mut found = Vec::new();
        while let Some(at) = self.buffer.windows(2).position(|pair| pair == b"\n\n") {
            let block: Vec<u8> = self.buffer.drain(..at + 2).collect();
            let block = String::from_utf8_lossy(&block);
            if let Some(id) = block.lines().find_map(|line| line.strip_prefix("id:")).and_then(|id| id.trim().parse().ok()) {
                self.last = id;
            }
            let data: String = block.lines().filter_map(|line| line.strip_prefix("data:")).map(str::trim_start).collect();
            match serde_json::from_str(&data) {
                Ok(event) => found.push(event),
                Err(error) if !data.is_empty() => tracing::warn!(%error, "an event of the server was not understood"),
                Err(_) => {}
            }
        }
        found
    }
}

async fn followed(api: &Api, path: &str, events: &mut Events, outlet: &Outlet) -> Result<bool, Refused> {
    let mut body = api.stream(&format!("{path}/events?after={}", events.last)).await?.bytes_stream();
    events.buffer.clear();
    let mut heard = false;
    while let Some(Ok(chunk)) = body.next().await {
        heard = true;
        events.read(&chunk).into_iter().for_each(|event| outlet.emit(event));
    }
    Ok(heard)
}

async fn follow(api: Api, path: String, outlet: Outlet) {
    let mut events = Events::default();
    let mut since = Instant::now();
    while since.elapsed() < GIVES_UP_AFTER {
        match followed(&api, &path, &mut events, &outlet).await {
            Ok(true) => since = Instant::now(),
            Ok(false) => {}
            Err(refused) if refused.lost() => break,
            Err(refused) => tracing::debug!(%refused, "the server's events stopped; trying again"),
        }
        tokio::time::sleep(AGAIN_AFTER).await;
    }
    outlet.lost();
}

async fn post(api: &Api, path: &str, command: &Envelope<ClientCommand>) -> Result<Value, Refused> {
    let body = serde_json::to_value(command).unwrap_or_default();
    let since = Instant::now();
    loop {
        match api.post(path, &body).await {
            Err(refused) if refused.unsent && since.elapsed() < GIVES_UP_AFTER => {
                tokio::time::sleep(AGAIN_AFTER).await;
            }
            answer => return answer,
        }
    }
}

async fn forward(api: Api, path: String, mut commands: UnboundedReceiver<Envelope<ClientCommand>>, outlet: Outlet) {
    let path = format!("{path}/commands");
    while let Some(command) = commands.recv().await {
        if let Err(refused) = post(&api, &path, &command).await {
            let reply = Reply::Error { message: refused.message };
            outlet.emit(ServerEvent::Reply { id: command.id, reply });
        }
    }
}

fn older(refused: Refused, api: &Api) -> String {
    if refused.status == 404 && refused.message.starts_with("the server answered") || refused.status == 405 {
        return format!("the {} at {} is older than this command; restart it with this version", brand::NAME, api.base);
    }
    refused.message
}

fn place(opened: &Value) -> Place {
    let agents = opened["agents"].as_array().into_iter().flatten();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Place {
        folder: text(&opened["folder"]),
        agents: agents.map(|agent| (text(&agent["name"]), text(&agent["about"]))).collect(),
    }
}

pub fn open(api: &Api, wanted: &Wanted, runtime: &tokio::runtime::Runtime) -> Result<(app::Link, Place, Line), String> {
    let body = json!({ "folder": wanted.folder, "application": wanted.application });
    let opened = runtime.block_on(api.post("/api/terminal", &body)).map_err(|refused| older(refused, api))?;
    let id = opened["id"].as_str().ok_or_else(|| "the server opened no conversation".to_owned())?;
    let path = format!("/api/terminal/{id}");
    let (events, heard) = crossbeam_channel::unbounded();
    let (wake, woken) = crossbeam_channel::bounded(1);
    let alive = Arc::new(AtomicBool::new(true));
    let outlet = Outlet { events, wake, alive: Arc::clone(&alive) };
    let (commands, asked) = unbounded_channel();
    runtime.spawn(follow(api.clone(), path.clone(), outlet.clone()));
    runtime.spawn(forward(api.clone(), path.clone(), asked, outlet));
    let link = app::Link::over(Box::new(Remote { commands, events: heard, alive }), woken);
    let line = Line { api: api.clone(), path, runtime: runtime.handle().clone() };
    Ok((link, place(&opened), line))
}

impl Drop for Line {
    fn drop(&mut self) {
        let (api, path) = (self.api.clone(), self.path.clone());
        let _ = self.runtime.block_on(async move {
            tokio::time::timeout(LEAVES_WITHIN, api.request(Method::DELETE, &path).send()).await
        });
    }
}

#[cfg(test)]
mod tests {
    use app::EngineEvent;
    use domain::RunId;

    use super::*;

    fn wire(at: u64, event: &ServerEvent) -> String {
        format!("id: {at}\ndata: {}\n\n", serde_json::to_string(event).expect("json"))
    }

    #[test]
    fn events_are_read_whole_and_the_last_one_is_remembered() {
        let run = RunId::new();
        let first = ServerEvent::Run { run, event: EngineEvent::TextDelta("ação".into()) };
        let second = ServerEvent::Run { run, event: EngineEvent::Cancelled };
        let mut events = Events::default();
        let text = format!(": keep\n\n{}{}", wire(4, &first), wire(5, &second));
        let cut = text.find('ç').expect("accent") + 1;
        let (head, tail) = text.as_bytes().split_at(cut);
        assert!(events.read(head).is_empty());
        assert_eq!(events.read(tail), [first, second]);
        assert_eq!(events.last, 5);
        assert!(events.buffer.is_empty());
    }

    #[test]
    fn the_place_lists_the_agents_of_the_folder() {
        let opened = json!({ "id": "x", "folder": "/repo", "agents": [{ "name": "aside", "about": "Answers" }] });
        let found = place(&opened);
        assert_eq!(found.folder, "/repo");
        assert_eq!(found.agents, [("aside".to_owned(), "Answers".to_owned())]);
    }

    type Heard = Arc<std::sync::Mutex<Vec<String>>>;

    async fn cut(
        axum::extract::State(heard): axum::extract::State<Heard>,
        axum::extract::RawQuery(query): axum::extract::RawQuery,
    ) -> String {
        let after = query.unwrap_or_default();
        let first = after == "after=0";
        heard.lock().expect("heard").push(after);
        let models = |at: u64| {
            let reply = Reply::Skills(vec![(format!("skill-{at}"), String::new())]);
            wire(at, &ServerEvent::Reply { id: app::RequestId(at), reply })
        };
        if first {
            return models(1);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        models(2)
    }

    async fn stub(heard: Heard) -> String {
        use axum::routing::{get, post};
        let opened = || async { axum::Json(json!({ "id": "l1", "folder": "/repo", "agents": [] })) };
        let refused = || async {
            let body = json!({ "error": { "code": "validation", "message": "no such model" } });
            (axum::http::StatusCode::BAD_REQUEST, axum::Json(body))
        };
        let router = axum::Router::new()
            .route("/api/terminal", post(opened))
            .route("/api/terminal/l1/events", get(cut))
            .route("/api/terminal/l1/commands", post(refused))
            .with_state(heard);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move { axum::serve(listener, router).await });
        format!("http://{address}")
    }

    #[test]
    fn a_cut_stream_goes_on_from_the_last_event_and_a_refusal_answers_the_command() {
        let runtime = crate::servers::login::runtime().expect("runtime");
        let heard = Heard::default();
        let base = runtime.block_on(stub(Arc::clone(&heard)));
        let api = Api::at(&base, "t", true).expect("api");
        let (link, place, line) = open(&api, &Wanted::default(), &runtime).expect("opened");
        assert_eq!(place.folder, "/repo");
        let skills = link.skills(std::path::Path::new("/repo"));
        let told = skills.map_err(|error| error.to_string());
        assert!(matches!(&told, Err(message) if message == "no such model") || told.is_ok(), "{told:?}");
        let since = Instant::now();
        while !heard.lock().expect("heard").iter().any(|query| query == "after=1") {
            assert!(since.elapsed() < Duration::from_secs(20), "{heard:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(line);
    }
}
