use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_engine::model::scripted::ScriptedModel;
use agent_engine::model::{ModelApi, ModelError};
use agent_engine::tools::builtin::schedules;
use agent_engine::tools::kept::Spoken as _;
use agent_engine::transcript::{Block, Message};
use agent_engine::{AgentEngine, ApiSource, Engine, RunHandle};
use crossbeam_channel::{Receiver, unbounded};
use domain::mail::{Correspondent, HostMail, Letter, Mail, Me, Outgoing};
use domain::{EngineEvent, ModelOption, PromptRequest, RunId, SessionId};

use super::*;
use crate::db::testing::{Place, on_postgres};
use crate::shared::Shared;
use crate::shared::sessions::DbSessions;

type Reply = Result<agent_engine::model::Reply, ModelError>;

struct Source(Arc<ScriptedModel>);

impl ApiSource for Source {
    fn api(&self, _: &PromptRequest) -> Result<Arc<dyn ModelApi>, ModelError> {
        Ok(Arc::clone(&self.0) as Arc<dyn ModelApi>)
    }
}

struct NoMail;

impl Mail for NoMail {
    fn others(&self, _: &Me, _: &str) -> Result<Vec<Correspondent>, String> {
        Ok(Vec::new())
    }

    fn send(&self, _: &Me, _: &Outgoing<'_>) -> Result<String, String> {
        Err("nobody".into())
    }

    fn take(&self, _: &Me, _: &str) -> Vec<Letter> {
        Vec::new()
    }

    fn read(&self, _: &str, _: &[String]) {}
}

struct Server {
    engine: Engine,
    model: Arc<ScriptedModel>,
    spoken: Arc<Spoken>,
    home: tempfile::TempDir,
    work: tempfile::TempDir,
}

impl Server {
    fn on(place: &Place, replies: Vec<Reply>) -> Self {
        let db = place.open();
        let sessions = DbSessions::on(&Shared::on(db.clone(), Path::new("/srv")));
        let (model, spoken) = (Arc::new(ScriptedModel::new(replies)), Arc::new(Spoken::on(db)));
        let engine = Engine::new(Arc::new(Source(Arc::clone(&model))), Arc::new(sessions))
            .with_spoken(Arc::clone(&spoken) as Arc<dyn kept::Spoken>);
        let (home, work) = (tempfile::tempdir().expect("home"), tempfile::tempdir().expect("work"));
        Server { engine, model, spoken, home, work }
    }

    fn run(&self, prompt: &str, resume: Option<&SessionId>, client: u64) -> Running {
        let mut request = PromptRequest::plain(self.work.path().into(), prompt, ModelOption::new("m1", "M"));
        request.policy.reviewer = domain::Reviewer::Human;
        request.session.resume = resume.cloned();
        request.host.mail = Some(HostMail(Arc::new(NoMail)));
        request.host.credentials.client = client;
        request.host.extensions.get_or_insert_with(Default::default).home = Some(self.home.path().to_path_buf());
        let (send, events) = unbounded();
        let send = Mutex::new(send);
        let sink = Arc::new(move |_: RunId, event: EngineEvent| drop(send.lock().expect("send").send(event)));
        let handle = self.engine.start(RunId::new(), &request, sink).expect("start");
        Running { handle, events }
    }

    fn told(&self) -> Vec<String> {
        let asked = self.model.asked();
        asked.last().map(|asked| asked.messages.iter().map(Message::text).collect()).unwrap_or_default()
    }

    fn times(&self, text: &str) -> usize {
        self.told().iter().map(|told| told.matches(text).count()).sum()
    }

    fn left(&self, session: &SessionId) -> Vec<String> {
        self.spoken.waiting(&session.0).expect("waiting").into_iter().map(|said| said.text).collect()
    }
}

struct Running {
    handle: Box<dyn RunHandle>,
    events: Receiver<EngineEvent>,
}

impl Running {
    fn until<T>(&self, wanted: impl Fn(&EngineEvent) -> Option<T>) -> T {
        loop {
            let event = self.events.recv_timeout(Duration::from_secs(30)).expect("an event");
            if let Some(found) = wanted(&event) {
                return found;
            }
            assert!(!event.is_terminal(), "ended first: {event:?}");
        }
    }

    fn session(&self) -> SessionId {
        self.until(|event| match event {
            EngineEvent::SessionStarted(session) => Some(session.clone()),
            _ => None,
        })
    }

    fn asked(&self) {
        self.until(|event| matches!(event, EngineEvent::Asked(_)).then_some(()));
    }

    fn completed(&self) {
        self.until(|event| matches!(event, EngineEvent::Completed { .. }).then_some(()));
    }

    fn stopped(mut self) {
        self.handle.cancel();
        self.until(|event| matches!(event, EngineEvent::Cancelled).then_some(()));
    }
}

fn says(text: &str) -> Reply {
    ScriptedModel::reply(vec![Block::Text(text.into())])
}

fn asks() -> Reply {
    let input = serde_json::json!({ "command": "touch made" });
    ScriptedModel::reply(vec![Block::ToolUse { id: "b".into(), name: "Bash".into(), input }])
}

fn fresh() -> u64 {
    agent_engine::tools::clients::fresh()
}

fn a_message_the_agent_did_not_reach_before_a_stop_is_heard_once_on_another_server(place: &Place) {
    let one = Server::on(place, vec![asks()]);
    let mut run = one.run("begin", None, fresh());
    let session = run.session();
    run.asked();
    run.handle.tell("also the tests".into()).expect("accepted");
    assert_eq!(one.left(&session), ["also the tests"], "kept as soon as it is accepted");
    run.stopped();
    assert_eq!(one.left(&session), ["also the tests"], "a stop drops nothing");

    let two = Server::on(place, vec![says("Done."), says("With the tests.")]);
    two.run("go on", Some(&session), fresh()).completed();
    assert_eq!(two.times("also the tests"), 1, "{:?}", two.told());
    assert!(two.left(&session).is_empty(), "heard");

    let three = Server::on(place, vec![says("Yes.")]);
    three.run("and now?", Some(&session), fresh()).completed();
    assert_eq!(three.times("also the tests"), 1, "never twice");
}

fn a_message_already_in_the_transcript_of_a_server_that_died_is_not_told_again(place: &Place) {
    let one = Server::on(place, vec![says("Done.")]);
    let run = one.run("begin", None, fresh());
    let session = run.session();
    run.completed();
    let said = Said::now("also the docs");
    one.spoken.keep(&session.0, &said).expect("kept");
    let sessions = DbSessions::on(&Shared::on(place.open(), Path::new("/srv")));
    let mut history = agent_engine::sessions::Sessions::load_for(&sessions, one.work.path(), &session).expect("history");
    history.push(Message::user(said.told()));
    agent_engine::sessions::Sessions::save_for(&sessions, one.work.path(), &session, &history).expect("saved");

    let two = Server::on(place, vec![says("Ok.")]);
    two.run("go on", Some(&session), fresh()).completed();
    assert_eq!(two.times("also the docs"), 1, "{:?}", two.told());
    assert!(two.left(&session).is_empty(), "and it is settled");
}

fn a_message_that_arrived_too_late_wakes_the_conversation_once(place: &Place) {
    let one = Server::on(place, vec![says("Done.")]);
    let run = one.run("begin", None, fresh());
    let session = run.session();
    run.completed();
    one.spoken.keep(&session.0, &Said::now("too late?")).expect("kept");

    let two = Server::on(place, vec![says("Not too late.")]);
    assert_eq!(two.spoken.to_wake(), Ok(vec![session.0.clone()]));
    let taken = two.spoken.take_to_wake(&session.0, true).expect("taken");
    assert!(one.spoken.take_to_wake(&session.0, true).expect("taken").is_empty(), "by one server only");
    assert_eq!(one.spoken.to_wake(), Ok(Vec::new()), "and not again right away");
    let (told, shown) = domain::said::together(&taken);
    assert_eq!(shown, "too late?");
    two.run(&told, Some(&session), fresh()).completed();
    assert_eq!((two.times("too late?"), two.model.asked().len()), (1, 1), "{:?}", two.told());
    assert!(two.left(&session).is_empty());
}

fn a_message_of_a_conversation_the_person_stopped_waits_for_the_next_one(place: &Place) {
    let one = Server::on(place, Vec::new());
    one.spoken.keep("s1", &Said::now("later")).expect("kept");
    one.spoken.rests("s1").expect("rests");
    assert_eq!(one.spoken.to_wake(), Ok(Vec::new()));
    assert_eq!(one.left(&SessionId("s1".into())), ["later"]);
}

fn a_wakeup_survives_the_server_where_it_was_asked(place: &Place) {
    let one = Server::on(place, vec![says("Done.")]);
    let (here, there) = (fresh(), fresh());
    let run = one.run("begin", None, here);
    let session = run.session();
    run.completed();
    let at = schedules::now() + 600;
    let host = kept::HostSpoken(Arc::clone(&one.spoken) as Arc<dyn kept::Spoken>);
    schedules::add_kept(here, (&host, &session.0), "look at the deploy", at).expect("scheduled");
    schedules::forget_client(here);
    assert_eq!(one.spoken.to_wake(), Ok(Vec::new()), "not due yet");

    let two = Server::on(place, vec![says("Waiting."), says("Deployed.")]);
    two.run("go on", Some(&session), there).completed();
    let due = schedules::take_due(there, at);
    assert_eq!(due.len(), 1, "another server remembers it");
    assert!(due[0].prompt.ends_with("look at the deploy"));
    assert_eq!(two.left(&session).len(), 1, "until the agent has it");
    two.run(&due[0].prompt, Some(&session), there).completed();
    assert!(two.left(&session).is_empty() && schedules::list(there).is_empty(), "it fires once");
}

fn an_answer_is_shown_by_every_server(place: &Place) {
    let (one, two) = (Server::on(place, Vec::new()), Server::on(place, Vec::new()));
    let answer = serde_json::json!({ "id": "a1", "answer": "sim" });
    one.spoken.keep_answer("s1", "a1", &answer).expect("kept");
    one.spoken.keep_answer("s1", "a1", &answer).expect("again");
    assert_eq!(two.spoken.answered("s1"), Ok(vec![answer]));
    assert_eq!(two.spoken.answered("s2"), Ok(Vec::new()));
}

#[test]
fn after_a_stop() {
    a_message_the_agent_did_not_reach_before_a_stop_is_heard_once_on_another_server(&Place::file());
}

#[test]
fn after_a_kill() {
    a_message_already_in_the_transcript_of_a_server_that_died_is_not_told_again(&Place::file());
}

#[test]
fn too_late() {
    a_message_that_arrived_too_late_wakes_the_conversation_once(&Place::file());
}

#[test]
fn rests() {
    a_message_of_a_conversation_the_person_stopped_waits_for_the_next_one(&Place::file());
}

#[test]
fn wakeups() {
    a_wakeup_survives_the_server_where_it_was_asked(&Place::file());
}

#[test]
fn answers() {
    an_answer_is_shown_by_every_server(&Place::file());
}

on_postgres!(
    after_a_stop_on_postgres => a_message_the_agent_did_not_reach_before_a_stop_is_heard_once_on_another_server,
    after_a_kill_on_postgres => a_message_already_in_the_transcript_of_a_server_that_died_is_not_told_again,
    too_late_on_postgres => a_message_that_arrived_too_late_wakes_the_conversation_once,
    rests_on_postgres => a_message_of_a_conversation_the_person_stopped_waits_for_the_next_one,
    wakeups_on_postgres => a_wakeup_survives_the_server_where_it_was_asked,
    answers_on_postgres => an_answer_is_shown_by_every_server,
);
