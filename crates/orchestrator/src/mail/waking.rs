use domain::label::Read;
use domain::mail::Letter;
use domain::workflow::{ItemId, WorkItem};

use super::{Post, SESSION, event_of, fewest, hold, wakes};
use crate::api::Orchestrator;

#[derive(Debug, Clone, PartialEq)]
pub struct Waking {
    pub address: String,
    pub session: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Going {
    Free,
    Waiting,
    Busy,
    Ended,
}

fn idle(item: &WorkItem) -> bool {
    item.running_agents().is_empty() && item.impediment.is_none() && item.waiting_human()
}

fn session_of(item: &WorkItem) -> Option<String> {
    let begun = || item.input["session"].as_str().filter(|session| !session.is_empty()).map(str::to_owned);
    crate::context::sessions(item).pop().map(|ran| ran.session).or_else(begun)
}

impl Post {
    pub fn taken(&self, address: &str, holder: &str) -> Vec<Letter> {
        let letters = self.store.take_messages(address, holder, hold()).unwrap_or_else(|error| {
            tracing::warn!(%error, "the messages of a task could not be read");
            Vec::new()
        });
        letters
            .into_iter()
            .map(|letter| Letter {
                reads: serde_json::from_str::<Vec<Read>>(&letter.exposure)
                    .unwrap_or_else(|_| vec![domain::label::unknown()]),
                id: letter.id,
                from: letter.sender,
                title: letter.sender_title,
                text: letter.text,
                reply_to: letter.reply_to,
            })
            .collect()
    }

    pub fn released(&self, holder: &str) {
        if let Err(error) = self.store.release_messages(holder) {
            tracing::warn!(%error, "messages could not be given back; they come back by themselves");
        }
    }

    pub fn going(&self, session: &str) -> Going {
        let address = self.address_of(session);
        if address.starts_with(SESSION) {
            return Going::Free;
        }
        match self.store.item(&ItemId::from(address.as_str())) {
            Ok(Some(item)) if item.is_ended() => Going::Ended,
            Ok(Some(item)) if idle(&item) => Going::Waiting,
            Ok(Some(_)) => Going::Busy,
            Ok(None) => Going::Ended,
            Err(error) => {
                tracing::warn!(%error, "the task of a conversation could not be read");
                Going::Busy
            }
        }
    }

    pub fn may_wake(&self, address: &str) -> bool {
        let declared = match self.store.item(&ItemId::from(address)) {
            Ok(Some(item)) => self.declared(&item).wakes,
            _ => None,
        };
        self.store.may_wake(address, fewest(wakes(), [declared])).unwrap_or(false)
    }

    pub fn not_woken(&self, address: &str) {
        if let Err(error) = self.store.not_woken(address) {
            tracing::warn!(%error, "a wake that did not begin still counts against the limit of its task");
        }
    }

    pub fn to_wake(&self) -> Vec<Waking> {
        let Ok(awaited) = self.store.awaited_messages() else { return Vec::new() };
        awaited.into_iter().filter_map(|address| self.waking(address)).collect()
    }

    fn waking(&self, address: String) -> Option<Waking> {
        if let Some(session) = address.strip_prefix(SESSION) {
            return Some(Waking { session: session.to_owned(), address });
        }
        let item = self.store.item(&ItemId::from(address.as_str())).ok()?;
        let item = item.filter(|item| !item.is_ended());
        let Some(item) = item else {
            self.returned(&address);
            return None;
        };
        if !idle(&item) || !self.declared(&item).wakes_up() {
            return None;
        }
        Some(Waking { session: session_of(&item)?, address })
    }

    fn returned(&self, address: &str) {
        let holder = uuid::Uuid::new_v4().to_string();
        for letter in self.taken(address, &holder) {
            self.give_back(address, &letter);
        }
    }

    fn give_back(&self, address: &str, letter: &Letter) {
        let id = format!("{}:unread", letter.id);
        let told = "The task ended without reading your message.";
        let ended = self.store.item(&ItemId::from(letter.from.as_str())).ok().flatten().is_none_or(|item| item.is_ended());
        let bounce = letter.id.ends_with(":unread");
        let kept = if ended || bounce {
            Ok(())
        } else {
            let posting = store::Posting {
                id: &id,
                sender: address,
                sender_title: "system",
                target: &letter.from,
                text: told,
                reply_to: Some(&letter.id),
                exposure: "[]",
                by: Some("system"),
                keep: super::kept_for(),
                most: usize::MAX,
            };
            self.store.post_message(&posting).and_then(|_| self.store.release_messages(&id))
        };
        let settled = kept.and_then(|()| self.store.settle_message(&letter.id).map(|_| ()));
        if let Err(error) = settled {
            tracing::warn!(%error, "the sender could not be told its message was not read");
        }
        if let Some(shared) = self.shared() {
            let event = event_of(&id, (address, "system"), &letter.from, told);
            if let Err(error) = Orchestrator::of(shared).deliver_event(&event) {
                tracing::warn!(%error, "a task waiting for an answer could not be told");
            }
        }
    }
}

pub fn exposed(session: &str, letters: &[Letter]) -> Result<(), String> {
    let mut reads = Vec::new();
    domain::label::joined(&mut reads, letters.iter().flat_map(|letter| letter.reads.clone()));
    match domain::label::exposure().filter(|_| !reads.is_empty()) {
        Some(exposure) => exposure.keep(session, &reads),
        None => Ok(()),
    }
}

impl Orchestrator {
    pub fn post(&self) -> Option<&std::sync::Arc<Post>> {
        self.shared.config.mail.as_ref()
    }
}
