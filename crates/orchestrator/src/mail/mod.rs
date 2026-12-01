mod declared;
mod waking;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use connectors::{Connectors, ExternalEvent};
use domain::connection::{Capability, ConnectionId};
use domain::effect::{Call, IdempotencyKey};
use domain::label::Read;
use domain::mail::{Correspondent, Letter, Mail, Me, Outgoing};
use domain::principal::LOCAL_USER;
use domain::tenancy::Owner;
use domain::workflow::ledger::title_of;
use domain::workflow::{ItemId, StepState, WorkItem};
use serde_json::{Value, json};
use store::{Posted, Posting, Store};

use crate::agent::Failure;
use crate::api::Orchestrator;
use crate::shared::Shared;
use declared::{Declared, FILES, fewest, files, values};
pub use waking::{Going, Waking, exposed};

pub const RECEIVED: &str = "message.received";
pub const SEND: &str = "items.message";
const SESSION: &str = "session:";
const UNKNOWN: Duration = Duration::from_secs(10);
const GOAL: usize = 160;
const PREFIX: usize = 6;
const MOST_RELATED: usize = 8;
const DAY: u64 = 86_400;

fn short_enough(text: &str) -> Result<(), String> {
    let most = number(brand::messages::TEXT_KB.get(), 64).saturating_mul(1024);
    if text.len() <= most {
        return Ok(());
    }
    Err(format!("The message has {} bytes and the most is {most}. Send a shorter one, or point to a file.", text.len()))
}

fn number(text: &str, fallback: usize) -> usize {
    text.trim().parse::<usize>().ok().filter(|number| *number > 0).unwrap_or(fallback)
}

fn exchange() -> usize {
    number(brand::messages::EXCHANGE.get(), 40)
}

fn wakes() -> usize {
    number(brand::messages::WAKES.get(), 20)
}

fn listed() -> usize {
    number(brand::messages::LISTED.get(), 40)
}

fn hold() -> Duration {
    brand::messages::HOLD_SECONDS.seconds(1..=86_400, 1800)
}

fn kept_for() -> Duration {
    Duration::from_secs(DAY.saturating_mul(u64::try_from(number(brand::messages::KEEP_DAYS.get(), 7)).unwrap_or(7)))
}

pub struct Post {
    store: Arc<Store>,
    connectors: Arc<Connectors>,
    shared: OnceLock<Weak<Shared>>,
    addresses: Mutex<HashMap<String, (String, Option<Instant>)>>,
}

impl std::fmt::Debug for Post {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Post").finish_non_exhaustive()
    }
}

struct Writer {
    address: String,
    title: String,
    item: Option<WorkItem>,
    owner: String,
    circle: Vec<String>,
}

fn said(error: impl std::fmt::Display) -> String {
    tracing::warn!(%error, "the messages between tasks could not be reached");
    "The messages between tasks could not be reached; try again.".to_owned()
}

fn state_of(item: &WorkItem) -> &'static str {
    if item.is_ended() {
        "ended"
    } else if !item.running_agents().is_empty() {
        "running"
    } else if item.impediment.is_some() {
        "blocked"
    } else if item.waiting_human() {
        "waiting"
    } else {
        "idle"
    }
}

fn goal_of(item: &WorkItem) -> String {
    let text = item.input["description"].as_str().or(item.input["text"].as_str()).unwrap_or_default();
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    line.chars().take(GOAL).collect()
}

fn shown(item: &WorkItem) -> Correspondent {
    let step = item.steps.iter().rev().find(|run| matches!(run.state, StepState::Running | StepState::WaitingHuman));
    Correspondent {
        id: item.id.to_string(),
        title: title_of(item),
        goal: goal_of(item),
        application: item.input["application"]["name"].as_str().unwrap_or_default().to_owned(),
        workflow: item.workflow.clone(),
        branch: crate::views::branch(item),
        step: step.map(|run| run.id.clone()).unwrap_or_default(),
        state: state_of(item).to_owned(),
    }
}

fn names_of(item: &WorkItem) -> Vec<String> {
    let given = item.input["title"].as_str().unwrap_or_default().to_owned();
    [title_of(item), given].into_iter().map(|name| name.trim().to_lowercase()).filter(|name| !name.is_empty()).collect()
}

fn answers_query(item: &WorkItem, query: &str) -> bool {
    let found = shown(item);
    let query = query.to_lowercase();
    let mut texts = names_of(item);
    let told = [&found.id, &found.goal, &found.application, &found.workflow, &found.branch];
    texts.extend(told.into_iter().map(|text| text.to_lowercase()));
    query.split_whitespace().all(|word| texts.iter().any(|text| text.contains(word)))
}

impl Post {
    pub fn new(store: Arc<Store>, connectors: Arc<Connectors>) -> Arc<Self> {
        Arc::new(Self { store, connectors, shared: OnceLock::new(), addresses: Mutex::default() })
    }

    pub(crate) fn attach(&self, shared: &Arc<Shared>) {
        let _ = self.shared.set(Arc::downgrade(shared));
    }

    fn shared(&self) -> Option<Arc<Shared>> {
        self.shared.get().and_then(Weak::upgrade)
    }

    fn declared(&self, item: &WorkItem) -> Declared {
        let Some(shared) = self.shared() else { return Declared::default() };
        let shape = Orchestrator::of(shared).shape_within(&item.workflow, &item.input);
        shape.map(|shape| Declared::read(&shape)).unwrap_or_default()
    }

    pub fn address_of(&self, session: &str) -> String {
        let addresses = || self.addresses.lock().unwrap_or_else(PoisonError::into_inner);
        let known = addresses().get(session).cloned();
        if let Some((address, until)) = known
            && until.is_none_or(|until| until > Instant::now())
        {
            return address;
        }
        let items = self.store.items().unwrap_or_else(|error| {
            tracing::warn!(%error, "the items could not be read to find a session's task");
            Vec::new()
        });
        let runs = |item: &&WorkItem| {
            item.input["session"] == session || crate::context::sessions(item).iter().any(|ran| ran.session == session)
        };
        let found = match items.iter().find(runs) {
            Some(item) => (item.id.to_string(), None),
            None => (format!("{SESSION}{session}"), Some(Instant::now() + UNKNOWN)),
        };
        addresses().insert(session.to_owned(), found.clone());
        found.0
    }

    fn address(&self, me: &Me) -> String {
        me.item.clone().unwrap_or_else(|| self.address_of(&me.session))
    }

    fn writer(&self, me: &Me) -> Result<Writer, String> {
        let address = self.address(me);
        let item = self.store.item(&ItemId::from(address.as_str())).map_err(said)?;
        let title = item.as_ref().map_or_else(|| "conversation".to_owned(), title_of);
        let owner = me.owner.clone().unwrap_or_else(|| LOCAL_USER.to_owned());
        let mut circle = me.circle.clone();
        if !circle.contains(&owner) {
            circle.push(owner.clone());
        }
        Ok(Writer { address, title, item, owner, circle })
    }

    fn writer_of(&self, item: &WorkItem, owner: String) -> Result<Writer, String> {
        let circle = self.store.circle_of(&owner).map_err(said)?;
        Ok(Writer { address: item.id.to_string(), title: title_of(item), item: Some(item.clone()), owner, circle })
    }

    fn reaches(&self, writer: &Writer, item: &WorkItem) -> Result<bool, String> {
        let owner = crate::owners::of(&self.store, item);
        if owner == writer.owner || writer.circle.contains(&owner) {
            return Ok(true);
        }
        if matches!(Owner::parse(&owner), Some(Owner::Service(_))) {
            let theirs = self.store.circle_of(&owner).map_err(said)?;
            if theirs.iter().any(|key| writer.circle.contains(key)) {
                return Ok(true);
            }
        }
        self.store.wrote_to(item.id.as_str(), &writer.address).map_err(said)
    }

    fn within_reach(&self, writer: &Writer, ended: bool) -> Result<Vec<WorkItem>, String> {
        let all = if ended { self.store.items() } else { self.store.active_items() }.map_err(said)?;
        let mut found = Vec::new();
        for item in all.into_iter().filter(|item| item.id.as_str() != writer.address) {
            if self.reaches(writer, &item)? {
                found.push(item);
            }
        }
        Ok(found)
    }

    fn named(&self, writer: &Writer, to: &str) -> Result<WorkItem, String> {
        if to == writer.address {
            return Err("That is this task.".to_owned());
        }
        let exact = self.store.item(&ItemId::from(to)).map_err(said)?;
        if let Some(item) = exact
            && self.reaches(writer, &item)?
        {
            return Ok(item);
        }
        let open = self.within_reach(writer, false)?;
        let wanted = to.to_lowercase();
        let by = |test: &dyn Fn(&WorkItem) -> bool| open.iter().filter(|item| test(item)).collect::<Vec<_>>();
        let mut found = by(&|item| names_of(item).contains(&wanted));
        if found.is_empty() && to.len() >= PREFIX {
            found = by(&|item| item.id.as_str().starts_with(to));
        }
        if found.is_empty() {
            found = by(&|item| names_of(item).iter().any(|name| name.contains(&wanted)));
        }
        match found.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(format!("No task or conversation \"{to}\" within reach. ListSessions shows the ones there are.")),
            several => {
                let names: Vec<String> =
                    several.iter().take(MOST_RELATED).map(|item| format!("{} ({})", title_of(item), item.id)).collect();
                Err(format!("\"{to}\" names more than one. Say the id: {}", names.join("; ")))
            }
        }
    }

    fn admitted(&self, writer: &Writer, target: &WorkItem) -> Result<usize, String> {
        let theirs = self.declared(target);
        let mine = writer.item.as_ref().map(|item| self.declared(item)).unwrap_or_default();
        let from = writer.item.as_ref().map(|item| item.workflow.as_str()).unwrap_or_default();
        if !mine.may_write(&target.workflow) || !theirs.may_hear(from) {
            return Err(format!("The workflows of these tasks do not let them message each other ({}).", title_of(target)));
        }
        let requires = |item: &WorkItem| crate::data_policy::requires(&self.store, &self.connectors, &item.input, &Value::Null);
        if let Some(item) = &writer.item {
            let kept = requires(target);
            if kept.clone().stricter(&requires(item)) != kept {
                return Err("The data policy of this task does not let its content reach that one.".to_owned());
            }
        }
        Ok(fewest(exchange(), [mine.exchange, theirs.exchange]))
    }

    fn posted(
        &self,
        writer: &Writer,
        target: &WorkItem,
        (id, outgoing): (&str, &Outgoing<'_>),
        (reads, by): (&[Read], Option<&str>),
    ) -> Result<(), String> {
        if target.is_ended() {
            return Err(format!("{} already ended; nobody is there to read it.", title_of(target)));
        }
        short_enough(outgoing.text)?;
        let most = self.admitted(writer, target)?;
        let exposure = serde_json::to_string(reads).map_err(said)?;
        let posting = Posting {
            id,
            sender: &writer.address,
            sender_title: &writer.title,
            target: target.id.as_str(),
            text: outgoing.text,
            reply_to: outgoing.reply_to,
            exposure: &exposure,
            by,
            keep: kept_for(),
            most,
        };
        let outcome = self.store.post_message(&posting).map_err(said)?;
        let (from, to) = (writer.address.as_str(), target.id.as_str());
        tracing::info!(target: "audit", user = %by.unwrap_or(&writer.owner), message = id, from, to, outcome = ?outcome, "message.sent");
        match outcome {
            Posted::Sent => self.told(id, writer, target, outgoing),
            Posted::Blocked => Err("The user closed the channel between these two tasks.".to_owned()),
            Posted::TooMany => Err(format!(
                "These two tasks already exchanged {most} messages since the user last wrote. Stop messaging it and \
                 say what is still open."
            )),
        }
    }

    fn told(&self, id: &str, writer: &Writer, target: &WorkItem, outgoing: &Outgoing<'_>) -> Result<(), String> {
        let Some(shared) = self.shared() else { return self.store.release_messages(id).map_err(said) };
        let event = event_of(id, (&writer.address, &writer.title), target.id.as_str(), outgoing.text);
        let woken = Orchestrator::of(Arc::clone(&shared)).deliver_event(&event).map_err(said)?;
        if woken > 0 {
            self.store.settle_message(id).map_err(said)?;
        } else {
            self.store.release_messages(id).map_err(said)?;
        }
        for item in writer.item.iter().chain([target]) {
            shared.emit(crate::OrchestratorEvent::ItemChanged { item: item.id.clone(), version: item.version });
        }
        Ok(())
    }

    pub fn send_as(&self, item: &ItemId, outgoing: &Outgoing<'_>, person: &str, circle: &[String]) -> Result<String, String> {
        let found = self.store.item(item).map_err(said)?.ok_or("There is no such task.")?;
        let writer = Writer {
            address: item.to_string(),
            title: title_of(&found),
            item: Some(found),
            owner: person.to_owned(),
            circle: circle.to_vec(),
        };
        let target = self.named(&writer, outgoing.to)?;
        let id = uuid::Uuid::new_v4().to_string();
        self.posted(&writer, &target, (&id, outgoing), (&[], Some(person)))?;
        Ok(title_of(&target))
    }

    pub fn heard_from_person(&self, session: &str) {
        if let Err(error) = self.store.heard_from_person(&self.address_of(session)) {
            tracing::warn!(%error, "the limit of messages of a task could not start over");
        }
    }

    pub fn related(&self, me: &WorkItem, owner: &str) -> Vec<Correspondent> {
        let paths = self.declared(me).related;
        let Some(shared) = self.shared().filter(|_| !paths.is_empty()) else { return Vec::new() };
        let found = self.writer_of(me, owner.to_owned()).and_then(|writer| self.within_reach(&writer, false));
        let others = found.unwrap_or_default();
        let compared = |item: &WorkItem, path: &str| match path {
            FILES => files(&shared, item),
            _ => values(&crate::views::item_json(item), path),
        };
        let mine: Vec<_> = paths.iter().map(|path| compared(me, path)).collect();
        let near = |other: &&WorkItem| {
            paths.iter().zip(&mine).any(|(path, mine)| !mine.is_empty() && !compared(other, path).is_disjoint(mine))
        };
        others.iter().filter(near).take(MOST_RELATED).map(shown).collect()
    }
}

pub(crate) fn event_of(id: &str, (from, title): (&str, &str), to: &str, text: &str) -> ExternalEvent {
    ExternalEvent {
        id: id.to_owned(),
        connection: ConnectionId::from(crate::links::CAPABILITY),
        capability: Capability::from(crate::links::CAPABILITY),
        kind: RECEIVED.to_owned(),
        subject: to.to_owned(),
        data: json!({ "message": id, "from": from, "title": title, "to": to, "text": text }),
        at: jiff::Timestamp::now(),
        scope: String::new(),
        aliases: Vec::new(),
    }
}

pub(crate) fn unread(shared: &Shared, item: &ItemId) -> crate::error::Result<Vec<(i64, Value)>> {
    let letters = shared.store.messages_of(item.as_str())?;
    let mine = letters.into_iter().filter(|letter| letter.target == item.as_str());
    Ok(mine
        .filter(|letter| letter.state == "sent" || (letter.state == "delivered" && letter.posting))
        .map(|letter| {
            let from = (letter.sender.as_str(), letter.sender_title.as_str());
            let event = event_of(&letter.id, from, &letter.target, &letter.text);
            (letter.at, serde_json::to_value(event).unwrap_or(Value::Null))
        })
        .collect())
}

pub(crate) fn called(shared: &Shared, item: &ItemId, call: &Call, key: &IdempotencyKey) -> Result<Value, Failure> {
    let post = shared.config.mail.as_ref().ok_or_else(|| Failure::permanent("messages are not available here"))?;
    let text = |name: &str| call.args[name].as_str().map(str::trim).filter(|text| !text.is_empty());
    let missing = |name: &str| Failure::permanent(format!("the argument `{name}` is missing"));
    let outgoing = Outgoing {
        to: text("to").ok_or_else(|| missing("to"))?,
        text: text("text").ok_or_else(|| missing("text"))?,
        reply_to: text("replyTo"),
    };
    let id = key.to_string();
    let state = shared.item(item).map_err(|error| Failure::permanent(error.to_string()))?;
    let owner = crate::owners::of(&shared.store, &state);
    let reads = domain::label::reads(&state);
    let sent = post.writer_of(&state, owner).and_then(|writer| {
        let target = post.named(&writer, outgoing.to)?;
        post.posted(&writer, &target, (&id, &outgoing), (&reads, None))?;
        Ok(target.id)
    });
    sent.map(|to| json!({ "message": id, "to": to })).map_err(Failure::permanent)
}

impl Mail for Post {
    fn others(&self, me: &Me, query: &str) -> Result<Vec<Correspondent>, String> {
        let writer = self.writer(me)?;
        let found = self.within_reach(&writer, false)?;
        let mut all: Vec<Correspondent> = found.iter().rev().filter(|one| answers_query(one, query)).map(shown).collect();
        all.truncate(listed());
        Ok(all)
    }

    fn send(&self, me: &Me, outgoing: &Outgoing<'_>) -> Result<String, String> {
        let writer = self.writer(me)?;
        let target = self.named(&writer, outgoing.to)?;
        let id = uuid::Uuid::new_v4().to_string();
        self.posted(&writer, &target, (&id, outgoing), (&me.reads, None))?;
        Ok(title_of(&target))
    }

    fn take(&self, me: &Me, holder: &str) -> Vec<Letter> {
        self.taken(&self.address(me), holder)
    }

    fn read(&self, holder: &str, ids: &[String]) {
        if let Err(error) = self.store.read_messages(holder, ids) {
            tracing::warn!(%error, "read messages could not be marked");
        }
    }
}
