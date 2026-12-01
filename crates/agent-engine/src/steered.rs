use std::sync::Mutex;

use domain::said::Said;
use platform::sync::Locked;

use crate::tools::kept::HostSpoken;

#[derive(Debug, Clone)]
struct Place {
    spoken: HostSpoken,
    session: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    Passing(String),
    Kept(Said),
}

impl Heard {
    pub fn text(&self) -> &str {
        match self {
            Self::Passing(text) => text,
            Self::Kept(said) => &said.text,
        }
    }

    pub fn told(&self) -> String {
        match self {
            Self::Passing(text) => format!("The user sent this message while you were working:\n{text}"),
            Self::Kept(said) => said.told(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Steered {
    place: Mutex<Option<Place>>,
    waiting: Mutex<Vec<Heard>>,
    given: Mutex<Vec<String>>,
}

impl Steered {
    pub fn kept_by(&self, spoken: HostSpoken, session: &str) {
        *self.place.locked() = Some(Place { spoken, session: session.to_owned() });
    }

    pub fn pass(&self, text: String) {
        self.waiting.locked().push(Heard::Passing(text));
    }

    pub fn tell(&self, text: String) -> Result<(), String> {
        let place = self.place.locked().clone();
        let Some(place) = place else {
            self.pass(text);
            return Ok(());
        };
        let said = Said::now(text);
        let mut waiting = self.waiting.locked();
        place.spoken.0.keep(&place.session, &said)?;
        waiting.push(Heard::Kept(said));
        Ok(())
    }

    pub fn recover(&self, seen: impl Fn(&Said) -> bool) -> Result<Vec<Said>, String> {
        let Some(place) = self.place.locked().clone() else { return Ok(Vec::new()) };
        let mut waiting = self.waiting.locked();
        let mut wakeups = Vec::new();
        let mut missed = Vec::new();
        for said in place.spoken.0.waiting(&place.session)? {
            let known = waiting.iter().any(|heard| matches!(heard, Heard::Kept(known) if known.id == said.id));
            if seen(&said) {
                self.given.locked().push(said.id);
            } else if said.due.is_some() {
                wakeups.push(said);
            } else if !known {
                missed.push(Heard::Kept(said));
            }
        }
        waiting.splice(0..0, missed);
        Ok(wakeups)
    }

    pub fn take(&self) -> Vec<Heard> {
        let mut waiting = self.waiting.locked();
        let mut given = self.given.locked();
        given.extend(waiting.iter().filter_map(|heard| match heard {
            Heard::Kept(said) => Some(said.id.clone()),
            Heard::Passing(_) => None,
        }));
        std::mem::take(&mut *waiting)
    }

    pub fn taken_back(&self) -> Vec<String> {
        let texts = self.take().iter().map(|heard| heard.text().to_owned()).collect();
        self.settle();
        texts
    }

    pub fn settle(&self) {
        let Some(place) = self.place.locked().clone() else { return };
        let mut given = self.given.locked();
        if given.is_empty() {
            return;
        }
        match place.spoken.0.heard(&place.session, &given) {
            Ok(()) => given.clear(),
            Err(error) => tracing::warn!(%error, "messages the agent already has are not marked yet"),
        }
    }
}
