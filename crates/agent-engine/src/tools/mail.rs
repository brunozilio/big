use std::sync::{Arc, Mutex};

use domain::inbox::Notice;
use domain::label::SessionReads;
use domain::mail::{Correspondent, HostMail, Me, Outgoing};
use platform::sync::Locked;
use serde_json::Value;

use super::{Outcome, Tool, Workspace};
use crate::model::ToolSpec;

#[derive(Debug, Clone)]
pub struct Mailbox {
    mail: HostMail,
    item: Option<String>,
    circle: Vec<String>,
    taken: Arc<Taken>,
}

#[derive(Debug)]
struct Taken {
    mail: HostMail,
    holder: String,
    unread: Mutex<Vec<String>>,
}

impl Taken {
    fn settle(&self) {
        let unread = std::mem::take(&mut *self.unread.locked());
        if !unread.is_empty() {
            self.mail.0.read(&self.holder, &unread);
        }
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.settle();
    }
}

impl Mailbox {
    pub fn of(request: &domain::PromptRequest) -> Option<Self> {
        let talks = request.session.command.is_none() && request.session.teammate.is_none();
        let mail = request.host.mail.clone().filter(|_| talks)?;
        let holder = uuid::Uuid::new_v4().to_string();
        let taken = Taken { mail: mail.clone(), holder, unread: Mutex::default() };
        Some(Self {
            mail,
            item: request.host.attribution.item.as_ref().map(ToString::to_string),
            circle: request.host.circle.clone(),
            taken: Arc::new(taken),
        })
    }

    fn me(&self, workspace: &Workspace) -> Me {
        let held = |reads: &Option<SessionReads>| reads.as_ref().map(SessionReads::held).unwrap_or_default();
        let mut reads = held(&workspace.credentials.reads);
        domain::label::joined(&mut reads, held(&workspace.credentials.exposed));
        Me {
            item: self.item.clone(),
            session: workspace.session_id.clone(),
            owner: workspace.owner.clone(),
            circle: self.circle.clone(),
            reads,
        }
    }

    pub fn others(&self, workspace: &Workspace, query: &str) -> Result<Vec<Correspondent>, String> {
        self.mail.0.others(&self.me(workspace), query)
    }

    pub fn arrived(&self, workspace: &Workspace, seen: impl Fn(&str) -> bool) -> Vec<Notice> {
        self.taken.settle();
        let letters = self.mail.0.take(&self.me(workspace), &self.taken.holder);
        let mut notices = Vec::new();
        for letter in letters {
            self.taken.unread.locked().push(letter.id.clone());
            if seen(&letter.id) {
                continue;
            }
            for read in &letter.reads {
                let kept = [&workspace.credentials.reads, &workspace.credentials.exposed];
                kept.into_iter().flatten().for_each(|reads| reads.keep(read.clone()));
            }
            notices.push(letter.notice());
        }
        notices
    }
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
        format!("to {}", input["to"].as_str().unwrap_or_default())
    }

    fn run(&self, input: &Value, workspace: &Workspace) -> Outcome {
        let Some(mailbox) = &workspace.services.mail else {
            return Outcome::error("This session cannot message other tasks.");
        };
        let field = |name: &str| input[name].as_str().map(str::trim).filter(|text| !text.is_empty());
        let (Some(to), Some(text)) = (field("to"), field("message")) else {
            return Outcome::error("Missing required parameter `to` or `message`.");
        };
        let outgoing = Outgoing { to, text, reply_to: field("reply_to") };
        match mailbox.mail.0.send(&mailbox.me(workspace), &outgoing) {
            Ok(title) => Outcome::ok(format!("Sent to {title}; its answer, if any, reaches you as an event.")),
            Err(error) => Outcome::error(error),
        }
    }
}
