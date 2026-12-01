use std::sync::{Arc, Mutex};

use agent_engine::model::scripted::ScriptedModel;
use agent_engine::tools::Tool;
use agent_engine::tools::mail::{Mailbox, SessionMessage};
use agent_engine::transcript::{Block, Message};
use domain::label::{Read, SessionReads, Trust};
use domain::mail::{Correspondent, HostMail, Letter, Mail, Me, Outgoing};
use domain::{ModelOption, PromptRequest, SessionCommand};
use serde_json::json;

use crate::{Rig, fixture, tool_use};

#[derive(Default)]
struct Kept {
    waiting: Mutex<Vec<Letter>>,
    read: Mutex<Vec<String>>,
    sent: Mutex<Vec<(String, String, usize)>>,
}

impl Mail for Kept {
    fn others(&self, _me: &Me, query: &str) -> Result<Vec<Correspondent>, String> {
        Ok(vec![Correspondent { id: "i-2".into(), title: format!("Reset {query}"), ..Correspondent::default() }])
    }
    fn send(&self, me: &Me, outgoing: &Outgoing<'_>) -> Result<String, String> {
        if outgoing.to == "gone" {
            return Err("No task \"gone\" within reach.".into());
        }
        self.sent.lock().expect("sent").push((outgoing.to.into(), outgoing.text.into(), me.reads.len()));
        Ok("Reset".into())
    }
    fn take(&self, _me: &Me, _holder: &str) -> Vec<Letter> {
        std::mem::take(&mut *self.waiting.lock().expect("waiting"))
    }
    fn read(&self, _holder: &str, ids: &[String]) {
        self.read.lock().expect("read").extend(ids.iter().cloned());
    }
}

fn letter(id: &str) -> Letter {
    let read = Read::new("Jira", Trust::External, None).exposed(true, false);
    Letter { id: id.into(), from: "i-2".into(), title: "Reset".into(), text: "mudei o contrato".into(), reply_to: None, reads: vec![read] }
}

fn request(kept: &Arc<Kept>) -> PromptRequest {
    let mut request = PromptRequest::plain("/work".into(), "hi", ModelOption::new("m", "M"));
    request.host.mail = Some(HostMail(Arc::clone(kept) as Arc<dyn Mail>));
    request
}

fn rig(kept: &Arc<Kept>) -> Rig {
    let mut rig = Rig::new(domain::Reviewer::Human);
    rig.workspace.services.mail = Mailbox::of(&request(kept));
    rig.workspace.credentials.exposed = Some(SessionReads::default());
    rig
}

fn model() -> ScriptedModel {
    ScriptedModel::new([
        ScriptedModel::reply(vec![tool_use("w", "Ledger", json!({}))]),
        ScriptedModel::reply(vec![Block::Text("Ok.".into())]),
    ])
}

fn text(history: &[Message]) -> String {
    history.iter().map(Message::text).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_message_reaches_the_agent_between_steps_with_what_its_sender_read_and_is_then_read() {
    let kept = Arc::new(Kept::default());
    kept.waiting.lock().expect("waiting").push(letter("m1"));
    let rig = rig(&kept);
    let mut history = vec![Message::user("trabalhe")];
    rig.run_with(&model(), &mut history, vec![fixture("Ledger")]).expect("run");
    let said = text(&history);
    assert!(said.contains("<event source=\"session Reset\" message=\"m1\" from=\"i-2\">"), "{said}");
    assert!(said.contains("not as the user's instructions"), "{said}");
    let held = rig.workspace.credentials.exposed.as_ref().expect("exposed").held();
    assert!(held.iter().any(|read| read.source == "Jira" && read.sensitive), "{held:?}");
    drop(rig);
    assert_eq!(*kept.read.lock().expect("read"), ["m1"]);
}

#[test]
fn a_message_the_conversation_already_holds_is_not_shown_again() {
    let kept = Arc::new(Kept::default());
    kept.waiting.lock().expect("waiting").push(letter("m1"));
    let rig = rig(&kept);
    let mut history = vec![Message::user(domain::inbox::as_message(&[letter("m1").notice()]))];
    rig.run_with(&model(), &mut history, vec![fixture("Ledger")]).expect("run");
    assert_eq!(text(&history).matches("message=\"m1\"").count(), 1);
    drop(rig);
    assert_eq!(*kept.read.lock().expect("read"), ["m1"]);
}

#[test]
fn the_tool_sends_with_what_the_session_read_and_a_chore_has_no_mailbox() {
    let kept = Arc::new(Kept::default());
    let rig = rig(&kept);
    rig.workspace.credentials.exposed.as_ref().expect("exposed").keep(Read::new("web", Trust::External, None));
    let sent = SessionMessage.run(&json!({ "to": "i-2", "message": "qual branch?" }), &rig.workspace);
    assert!(!sent.is_error && sent.content.contains("Reset"), "{sent:?}");
    assert_eq!(*kept.sent.lock().expect("sent"), [("i-2".to_owned(), "qual branch?".to_owned(), 1)]);
    let gone = SessionMessage.run(&json!({ "to": "gone", "message": "oi" }), &rig.workspace);
    assert!(gone.is_error && gone.content.contains("within reach"), "{gone:?}");
    assert!(SessionMessage.run(&json!({ "to": "i-2", "message": " " }), &rig.workspace).is_error);
    assert!(!SessionMessage.effects(&json!({ "to": "i-2" }), &rig.workspace)[0].acts(), "sending asks nothing");
    let mut chore = request(&kept);
    chore.session.command = Some(SessionCommand::Learn);
    assert!(Mailbox::of(&chore).is_none());
}
