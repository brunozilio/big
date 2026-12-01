use std::time::Instant;

use database::Claim;

use super::{Together, locked};
use crate::error::{ApiError, ApiResult};

const PLACE: &str = "place:";
pub const LINE: &str = "line:";

#[derive(Debug, Clone)]
pub struct Place {
    pub claim: Claim,
    taken: Instant,
    used: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum At {
    Here,
    Nobody,
    There(String),
}

impl Together {
    fn at(&self, holder: Option<String>) -> At {
        match holder.as_deref().map(|holder| holder.split('.').next().unwrap_or(holder)) {
            None => At::Nobody,
            Some(server) if server == self.id => At::Here,
            Some(server) => At::There(server.to_owned()),
        }
    }

    fn held(&self, name: &str) -> ApiResult<At> {
        Ok(self.at(self.store.holder_of(name)?))
    }

    pub fn answering(&self, session: &str) -> ApiResult<At> {
        self.held(&format!("{}{session}", app::SESSION_CLAIM))
    }

    fn placed(&self, session: &str) -> ApiResult<At> {
        match self.answering(session)? {
            At::Nobody => self.held(&format!("{PLACE}{session}")),
            found => Ok(found),
        }
    }

    pub fn session(&self, session: &str) -> ApiResult<At> {
        match self.placed(session)? {
            At::Nobody => self.step(session),
            found => Ok(found),
        }
    }

    pub fn held_elsewhere(&self, session: &str) -> bool {
        matches!(self.session(session), Ok(At::There(_)))
    }

    pub fn settled(&self, session: &str) -> ApiResult<At> {
        match self.placed(session)? {
            At::Nobody => {
                if let found @ At::There(_) = self.step(session)? {
                    return Ok(found);
                }
            }
            At::Here => {
                if let Some(place) = locked(&self.places).get_mut(session) {
                    place.used = Instant::now();
                }
                return Ok(At::Here);
            }
            found => return Ok(found),
        }
        let name = format!("{PLACE}{session}");
        let taken = Claim::take(self.store.database(), &name, &self.id, self.lease_ms()).map_err(ApiError::failed)?;
        match taken {
            Some(claim) => {
                let now = Instant::now();
                locked(&self.places).insert(session.to_owned(), Place { claim, taken: now, used: now });
                Ok(At::Here)
            }
            None => self.placed(session),
        }
    }

    pub fn line(&self, id: &str) -> ApiResult<At> {
        self.held(&format!("{LINE}{id}"))
    }

    pub fn line_opened(&self, id: &str) -> ApiResult<()> {
        let name = format!("{LINE}{id}");
        Claim::take(self.store.database(), &name, &self.id, self.lease_ms()).map_err(ApiError::failed)?;
        locked(&self.lines).push(id.to_owned());
        Ok(())
    }

    pub fn line_closed(&self, id: &str) {
        locked(&self.lines).retain(|known| known != id);
        let name = format!("{LINE}{id}");
        let mine = Claim::take(self.store.database(), &name, &self.id, self.lease_ms());
        if let Ok(Some(claim)) = mine
            && let Err(error) = claim.release(self.store.database())
        {
            tracing::warn!(%error, "a terminal's place was not given back; it lapses by itself");
        }
    }

    pub(super) fn keep_lines(&self) {
        let open = locked(&self.lines).clone();
        for id in open {
            let name = format!("{LINE}{id}");
            if let Err(error) = Claim::take(self.store.database(), &name, &self.id, self.lease_ms()) {
                tracing::warn!(%error, "a terminal's place could not be kept");
            }
        }
    }

    pub(super) fn sweep(&self, standing: &[Claim], asked: Instant, used: &dyn Fn(&str) -> bool) -> Vec<String> {
        let places: Vec<(String, Place)> =
            locked(&self.places).iter().map(|(session, place)| (session.clone(), place.clone())).collect();
        let lingers = brand::coordination::PLACE_LINGER_SECONDS.seconds(0..=86_400, 60);
        let mut lost = Vec::new();
        for (session, place) in places {
            if place.taken >= asked {
                continue;
            }
            if !standing.contains(&place.claim) {
                locked(&self.places).remove(&session);
                lost.push(session);
            } else if used(&session) {
                if let Some(place) = locked(&self.places).get_mut(&session) {
                    place.used = Instant::now();
                }
            } else if place.used.elapsed() > lingers {
                self.left(&session);
            }
        }
        lost
    }

    pub(super) fn give_back(&self, used: &dyn Fn(&str) -> bool) {
        let all: Vec<String> = locked(&self.places).keys().cloned().collect();
        for session in all.iter().filter(|session| !used(session)) {
            self.left(session);
        }
    }

    pub(super) fn left(&self, session: &str) {
        let Some(place) = locked(&self.places).remove(session) else { return };
        if let Err(error) = place.claim.release(self.store.database()) {
            tracing::warn!(%error, "a conversation's place was not given back; it lapses by itself");
        }
    }

    pub(super) fn forsaken(&self) -> Vec<String> {
        locked(&self.places).drain().map(|(session, _)| session).collect()
    }
}
