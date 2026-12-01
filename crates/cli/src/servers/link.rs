use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use app::here::Here;
use app::{Backend, BackendError, ClientCommand, Envelope, Reply, ServerEvent};
use crossbeam_channel::{Receiver, Sender};
use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::Api;
use super::api::Refused;
use super::lent::{Lent, Next};

const GIVES_UP_AFTER: Duration = Duration::from_secs(50);
const AGAIN_AFTER: Duration = Duration::from_millis(500);
const LEAVES_WITHIN: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    pub folder: Option<String>,
    pub application: Option<String>,
    pub computer: Option<String>,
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
    lent: Option<Arc<Lent>>,
    api: Api,
    path: String,
    runtime: tokio::runtime::Handle,
}

struct Remote {
    commands: UnboundedSender<Envelope<ClientCommand>>,
    events: Receiver<ServerEvent>,
    outlet: Outlet,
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

    fn hear(&self, event: ServerEvent) {
        match &self.lent {
            Some(lent) => self.next(lent.heard(event)),
            None => self.emit(event),
        }
    }

    fn next(&self, next: Next) {
        match next {
            Next::Told(event) => self.emit(*event),
            Next::Refused(call, reason) => self.answer(call, Here::refused(&reason)),
            Next::Nothing => {}
            Next::Runs(call) => {
                let Some(lent) = &self.lent else { return };
                let (outlet, here) = (self.clone(), Arc::clone(lent.here()));
                let ran = std::thread::Builder::new().name("lent-call".into());
                let spawned = ran.spawn(move || outlet.answer(call.id, here.run(call.id, &call.tool, &call.input)));
                if let Err(error) = spawned {
                    tracing::error!(%error, "a call of the server could not be run here");
                }
            }
        }
    }

    fn answer(&self, call: u64, answer: Value) {
        let (api, path) = (self.api.clone(), format!("{}/calls/{call}", self.path));
        self.runtime.spawn(async move {
            if let Err(refused) = persisting(&api, &path, &answer).await {
                tracing::warn!(%refused, "what a call answered did not reach the server");
            }
        });
    }

    fn lost(&self) {
        self.alive.store(false, Ordering::SeqCst);
        let _ = self.wake.try_send(());
    }
}

impl Backend for Remote {
    fn send(&self, command: Envelope<ClientCommand>) -> Result<(), BackendError> {
        if let Some(next) = self.outlet.lent.as_ref().and_then(|lent| lent.sending(&command.payload)) {
            self.outlet.next(next);
            self.outlet.emit(ServerEvent::Reply { id: command.id, reply: Reply::Done });
            return Ok(());
        }
        self.commands.send(command).map_err(|_| BackendError::Disconnected)
    }

    fn try_recv(&self) -> Option<ServerEvent> {
        self.events.try_recv().ok()
    }

    fn alive(&self) -> bool {
        self.outlet.alive.load(Ordering::SeqCst) || !self.events.is_empty()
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
        events.read(&chunk).into_iter().for_each(|event| outlet.hear(event));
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

async fn persisting(api: &Api, path: &str, body: &Value) -> Result<Value, Refused> {
    let since = Instant::now();
    loop {
        match api.post(path, body).await {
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
        let body = serde_json::to_value(&command).unwrap_or_default();
        if let Err(refused) = persisting(&api, &path, &body).await {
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

fn asked_place(wanted: &Wanted, here: Option<&Here>) -> Value {
    let mut body = json!({ "folder": wanted.folder, "application": wanted.application });
    if let (Some(here), Some(name)) = (here, &wanted.computer) {
        body["computer"] = here.about();
        body["computer"]["name"] = json!(name);
    }
    body
}

pub fn open(
    api: &Api,
    wanted: &Wanted,
    here: Option<Here>,
    runtime: &tokio::runtime::Runtime,
) -> Result<(app::Link, Place, Line), String> {
    let body = asked_place(wanted, here.as_ref());
    let folder = here.as_ref().map(|here| here.folder().display().to_string());
    let opened = runtime.block_on(api.post("/api/terminal", &body)).map_err(|refused| older(refused, api))?;
    let id = opened["id"].as_str().ok_or_else(|| "the server opened no conversation".to_owned())?;
    let path = format!("/api/terminal/{id}");
    let (events, heard) = crossbeam_channel::unbounded();
    let (wake, woken) = crossbeam_channel::bounded(1);
    let alive = Arc::new(AtomicBool::new(true));
    let lent = here.map(|here| Arc::new(Lent::of(here)));
    let (api_of, path_of, runtime_of) = (api.clone(), path.clone(), runtime.handle().clone());
    let outlet = Outlet { events, wake, alive, lent, api: api_of, path: path_of, runtime: runtime_of };
    let (commands, asked) = unbounded_channel();
    runtime.spawn(follow(api.clone(), path.clone(), outlet.clone()));
    runtime.spawn(forward(api.clone(), path.clone(), asked, outlet.clone()));
    let link = app::Link::over(Box::new(Remote { commands, events: heard, outlet }), woken);
    let line = Line { api: api.clone(), path, runtime: runtime.handle().clone() };
    let mut place = place(&opened);
    if let Some(folder) = folder {
        place.folder = folder;
    }
    Ok((link, place, line))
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
        let (link, place, line) = open(&api, &Wanted::default(), None, &runtime).expect("opened");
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

    type Answers = Arc<std::sync::Mutex<Vec<(String, Value)>>>;

    async fn calling(answers: Answers) -> String {
        use axum::routing::{get, post};
        let opened = || async { axum::Json(json!({ "id": "l1", "folder": "/scratch", "agents": [] })) };
        let call = |at: u64, path: &str| {
            let input = json!({ "file_path": path });
            wire(at, &ServerEvent::Call { call: at, tool: "Read".into(), input })
        };
        let told = format!("{}{}", call(1, "a.txt"), call(2, "/etc/hosts"));
        let events = move || {
            let told = told.clone();
            async move { told }
        };
        let kept = |axum::extract::State(answers): axum::extract::State<Answers>,
                    axum::extract::Path(call): axum::extract::Path<String>,
                    axum::Json(answer): axum::Json<Value>| async move {
            answers.lock().expect("answers").push((call, answer));
        };
        let router = axum::Router::new()
            .route("/api/terminal", post(opened))
            .route("/api/terminal/l1/events", get(events))
            .route("/api/terminal/l1/calls/{call}", post(kept))
            .with_state(answers);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move { axum::serve(listener, router).await });
        format!("http://{address}")
    }

    #[test]
    fn a_lent_folder_answers_the_server_s_calls_and_refuses_what_is_outside_it() {
        let runtime = crate::servers::login::runtime().expect("runtime");
        let folder = tempfile::tempdir().expect("folder");
        std::fs::write(folder.path().join("a.txt"), "segredo de teste").expect("file");
        let here = Here::at(&folder.path().canonicalize().expect("real")).expect("here");
        let answers = Answers::default();
        let base = runtime.block_on(calling(Arc::clone(&answers)));
        let api = Api::at(&base, "t", false).expect("api");
        let wanted = Wanted { computer: Some("mac".into()), ..Wanted::default() };
        let (_link, place, line) = open(&api, &wanted, Some(here), &runtime).expect("opened");
        assert!(place.folder.contains(folder.path().file_name().and_then(|name| name.to_str()).expect("name")));
        let since = Instant::now();
        while answers.lock().expect("answers").len() < 2 {
            assert!(since.elapsed() < Duration::from_secs(30), "{answers:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
        let heard = answers.lock().expect("answers").clone();
        let of = |call: &str| heard.iter().find(|(id, _)| id == call).map(|(_, answer)| answer.clone()).expect("answer");
        assert!(of("1")["content"].as_str().is_some_and(|text| text.contains("segredo de teste")), "{heard:?}");
        assert_eq!(of("2")["is_error"], true, "{heard:?}");
        drop(line);
    }
}
