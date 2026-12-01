pub mod address;
mod inside;
mod keys;
mod places;
mod proxy;
#[cfg(test)]
mod proxy_tests;
mod route;
pub mod sign;
mod steps;
#[cfg(test)]
pub mod testing;
mod tick;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, Method};
use database::Claim;
use domain::principal::Principal;
use serde_json::{Value, json};
use store::{ServerRow, Store};

use crate::error::{ApiError, said};

pub use inside::{BROWSER, FLOW, RUN, VIEW, routes};
pub use places::At;
pub use route::{DISCOVERY, Forwarded, LEAVES, PREFIX, received, routed};
pub use tick::{rested, run};

const SERVER: &str = "server";
const MARK_BYTES: usize = 32;
const KEPT_ALIVE: Duration = Duration::from_secs(15);
const ASKED_AGAIN: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct Peers(Option<Arc<Together>>);

pub struct Together {
    pub id: String,
    pub store: Arc<Store>,
    secrets: Arc<dyn app::SecretStore>,
    keys: Mutex<Option<keys::Keys>>,
    turns: keys::Turns,
    skew: AtomicI64,
    leaving: AtomicBool,
    bounds: proxy::Bounds,
    address: Option<String>,
    http: reqwest::Client,
    runtime: tokio::runtime::Handle,
    nonces: sign::Nonces,
    verified: String,
    places: Mutex<HashMap<String, places::Place>>,
    lines: Mutex<Vec<String>>,
    steps: Mutex<steps::Steps>,
    nodes: Mutex<HashMap<String, String>>,
    silent: Mutex<HashMap<String, Instant>>,
    timing: Timing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub lease: Duration,
    pub renew: Duration,
}

impl Timing {
    pub fn configured() -> Result<Timing, String> {
        Timing::of(brand::coordination::LEASE_SECONDS.get(), brand::coordination::RENEW_SECONDS.get())
    }

    fn of(lease: &str, renew: &str) -> Result<Timing, String> {
        let seconds = |text: &str| text.trim().parse::<u64>().ok().filter(|value| (1..=86_400).contains(value));
        match seconds(lease).zip(seconds(renew)) {
            Some((lease, renew)) if renew < lease => {
                Ok(Timing { lease: Duration::from_secs(lease), renew: Duration::from_secs(renew) })
            }
            _ => Err("[coordination] lease_seconds and renew_seconds must be positive and renew_seconds less than lease_seconds".into()),
        }
    }

    pub fn lease_ms(self) -> i64 {
        i64::try_from(self.lease.as_millis()).unwrap_or(i64::MAX)
    }
}

#[derive(Debug)]
pub enum Away {
    Gone,
    NoAddress,
    Unreachable(String),
    Broken(String),
}

impl From<Away> for ApiError {
    fn from(away: Away) -> ApiError {
        tracing::warn!(?away, "what this request needs is on another server that did not answer");
        match away {
            Away::Broken(_) => ApiError::upstream("the other server stopped answering halfway"),
            Away::NoAddress => elsewhere(),
            Away::Gone | Away::Unreachable(_) => retry(),
        }
    }
}

pub fn elsewhere() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "elsewhere",
        said(
            "This is running on another server that this one cannot reach.",
            "Esto está corriendo en otro servidor al que este no llega.",
            "Isto está rodando em outro servidor que este não alcança.",
        ),
    )
}

pub fn retry() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "retry",
        said(
            "The server that was doing this did not answer. Try again in a moment.",
            "El servidor que hacía esto no respondió. Inténtalo de nuevo en un momento.",
            "O servidor que fazia isto não respondeu. Tente de novo em instantes.",
        ),
    )
}

impl std::fmt::Debug for Together {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Together").field("id", &self.id).finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Peers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Peers").field(&self.0.as_ref().map(|together| &together.id)).finish()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Peers {
    pub fn alone() -> Peers {
        Peers(None)
    }

    pub fn among(
        store: &Arc<Store>,
        services: &app::LocalServices,
        address: Option<String>,
        timing: Timing,
    ) -> Result<Peers, String> {
        let Some(server) = services.server().filter(|_| store.database().shared()) else { return Ok(Peers::alone()) };
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(connect_within())
            .tcp_keepalive(KEPT_ALIVE)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        let together = Together {
            id: server.to_owned(),
            store: Arc::clone(store),
            secrets: Arc::clone(&services.secrets),
            address,
            keys: Mutex::default(),
            turns: keys::Turns::configured(),
            skew: AtomicI64::new(0),
            leaving: AtomicBool::new(false),
            bounds: proxy::Bounds::configured(),
            http,
            runtime: tokio::runtime::Handle::current(),
            nonces: sign::Nonces::default(),
            verified: platform::crypto::hex(&platform::crypto::random(MARK_BYTES)?),
            places: Mutex::default(),
            lines: Mutex::default(),
            steps: Mutex::default(),
            nodes: Mutex::default(),
            silent: Mutex::default(),
            timing,
        };
        together.measured()?;
        together.keyed();
        together.announce()?;
        Ok(Peers(Some(Arc::new(together))))
    }

    pub fn together(&self) -> Option<&Arc<Together>> {
        self.0.as_ref()
    }

    pub fn verified(&self, headers: &HeaderMap) -> bool {
        self.0.as_ref().is_some_and(|together| {
            headers.get(sign::VERIFIED).and_then(|value| value.to_str().ok()) == Some(together.verified.as_str())
        })
    }

    pub fn person(&self, headers: &HeaderMap) -> Option<Principal> {
        if self.verified(headers) { sign::person_in(headers) } else { None }
    }

    pub fn leave(&self) {
        if let Some(together) = &self.0 {
            together.leave();
        }
    }
}

impl Together {
    fn announce(&self) -> Result<(), String> {
        self.measured()?;
        let address = self.address.as_ref().filter(|_| locked(&self.keys).is_some());
        let leaving = self.leaving.load(Ordering::SeqCst);
        let body = json!({ "address": address, "node": self.store.node(), "leaving": leaving }).to_string();
        let row = ServerRow { id: self.id.clone(), holder: self.id.clone(), body };
        let serving = Claim::serving(self.store.database(), &self.id, self.timing.lease_ms());
        serving.map_err(|error| error.to_string())?;
        self.store.put_server_row(SERVER, &row, self.timing.lease_ms()).map_err(|error| error.to_string())
    }

    fn measured(&self) -> Result<(), String> {
        let before = crate::marks::now_ms();
        let there = self.store.clock().map_err(|error| error.to_string())?;
        let here = before.midpoint(crate::marks::now_ms());
        self.skew.store(there - here, Ordering::Relaxed);
        Ok(())
    }

    pub fn clock(&self) -> i64 {
        crate::marks::now_ms() + self.skew.load(Ordering::Relaxed)
    }

    fn key(&self) -> Option<Vec<u8>> {
        locked(&self.keys).as_ref().map(|keys| keys.current.clone())
    }

    fn keyed(&self) {
        self.keyed_after(keys::READ_AGAIN);
    }

    fn keyed_after(&self, age: Duration) -> bool {
        if locked(&self.keys).as_ref().is_some_and(|keys| !keys.older_than(age)) {
            return false;
        }
        match keys::read(self.secrets.as_ref(), self.turns, self.clock()) {
            Ok(keys) => *locked(&self.keys) = Some(keys),
            Err(error) => {
                tracing::warn!(%error, "the secret the servers share could not be read; it is asked for again");
                return false;
            }
        }
        true
    }

    fn believed(&self, headers: &HeaderMap, asked: (&Method, &str)) -> Result<String, &'static str> {
        let now = self.clock();
        let keys = locked(&self.keys).clone().ok_or(sign::STRANGE)?;
        let mut found = Err(sign::STRANGE);
        for key in keys.believed(self.turns, now) {
            found = sign::verified(key, (&self.id, now), &self.nonces, headers, asked);
            if found != Err(sign::STRANGE) {
                break;
            }
        }
        found
    }

    async fn checked(self: &Arc<Self>, headers: &HeaderMap, asked: (&Method, &str)) -> Result<String, &'static str> {
        let found = self.believed(headers, asked);
        if found != Err(sign::STRANGE) {
            return found;
        }
        let reading = Arc::clone(self);
        let read = tokio::task::spawn_blocking(move || reading.keyed_after(keys::DOUBTED_AGAIN)).await;
        if matches!(read, Ok(true)) { self.believed(headers, asked) } else { found }
    }

    pub fn leaving(&self) {
        self.leaving.store(true, Ordering::SeqCst);
        if let Err(error) = self.announce() {
            tracing::warn!(error, "the other servers were not told that this one leaves");
        }
    }

    fn standing_in(&self) -> Option<String> {
        let rows = self.store.server_rows(SERVER).ok()?;
        let takes = |row: &ServerRow| {
            let body: Value = serde_json::from_str(&row.body).unwrap_or_default();
            row.id != self.id && body["address"].is_string() && body["leaving"] != true
        };
        rows.into_iter().find(takes).map(|row| row.id)
    }

    fn leave(&self) {
        let released = self
            .store
            .release_claims_of(&self.id)
            .and_then(|()| self.store.remove_server_rows_of(&self.id));
        if let Err(error) = released {
            tracing::warn!(%error, "what this server held was not given back; it lapses by itself");
        }
    }

    pub fn lease_ms(&self) -> i64 {
        self.timing.lease_ms()
    }

    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        self.runtime.spawn(work);
    }

    pub fn secrets(&self) -> &dyn app::SecretStore {
        self.secrets.as_ref()
    }

    pub fn stands(&self, server: &str) -> bool {
        self.store.server_row(SERVER, server).ok().flatten().is_some()
    }

    pub fn others(&self) -> Vec<String> {
        let rows = self.store.server_rows(SERVER).unwrap_or_else(|error| {
            tracing::warn!(%error, "the other servers could not be read");
            Vec::new()
        });
        rows.into_iter().map(|row| row.id).filter(|id| *id != self.id).collect()
    }

    fn address_of(&self, server: &str) -> Result<String, Away> {
        let row = self.store.server_row(SERVER, server).map_err(|error| Away::Unreachable(error.to_string()))?;
        let body: Value = row.and_then(|row| serde_json::from_str(&row.body).ok()).ok_or(Away::Gone)?;
        body["address"].as_str().map(str::to_owned).ok_or(Away::NoAddress)
    }

    fn headers(&self, to: &str, person: Option<&Principal>, sent: &sign::Sent<'_>) -> Result<HeaderMap, Away> {
        let key = self.key().ok_or(Away::NoAddress)?;
        sign::signed(&key, (&self.id, to, self.clock()), person, sent).map_err(Away::Broken)
    }

    fn posted(&self, to: &str, path: &str, body: &Value) -> Result<reqwest::RequestBuilder, Away> {
        let bytes = body.to_string().into_bytes();
        let sent = sign::Sent { method: &Method::POST, path, body: &bytes };
        let headers = self.headers(to, None, &sent)?;
        let address = self.address_of(to)?;
        let request = self.http.post(format!("{address}{path}")).headers(headers);
        Ok(request.header("content-type", "application/json").body(bytes))
    }

    pub async fn streamed(&self, to: &str, path: &str, body: &Value) -> Result<reqwest::Response, Away> {
        let answer = self.bounds.answered(self.posted(to, path, body)?).await?;
        let status = answer.status();
        if status.is_success() { Ok(answer) } else { Err(Away::Broken(status.to_string())) }
    }

    pub async fn call(&self, to: &str, path: &str, body: &Value, within: Duration) -> Result<Value, Away> {
        let answer = self.posted(to, path, body)?.timeout(within).send().await.map_err(away)?;
        let status = answer.status();
        let text = answer.text().await.map_err(away)?;
        if !status.is_success() {
            return Err(Away::Broken(format!("{status}: {text}")));
        }
        serde_json::from_str(&text).map_err(|error| Away::Broken(error.to_string()))
    }

    pub fn asked_unless_silent(
        self: &Arc<Self>,
        to: &str,
        path: &str,
        body: Value,
        within: Duration,
    ) -> Result<Value, Away> {
        if locked(&self.silent).get(to).is_some_and(|at| at.elapsed() < ASKED_AGAIN) {
            return Err(Away::Unreachable("it did not answer a moment ago".to_owned()));
        }
        let began = Instant::now();
        let answer = self.asked(to, path, body, within);
        match &answer {
            Err(away) if matches!(away, Away::Unreachable(_)) || began.elapsed() >= within => {
                locked(&self.silent).insert(to.to_owned(), Instant::now());
            }
            _ => {
                locked(&self.silent).remove(to);
            }
        }
        answer
    }

    pub fn asked(self: &Arc<Self>, to: &str, path: &str, body: Value, within: Duration) -> Result<Value, Away> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (together, to, path) = (Arc::clone(self), to.to_owned(), path.to_owned());
        self.runtime.spawn(async move {
            let _ = sender.send(together.call(&to, &path, &body, within).await);
        });
        let give_up = Instant::now() + within + connect_within() * 2;
        platform::runtime::off_worker(|| receiver.recv_timeout(give_up.saturating_duration_since(Instant::now())))
            .unwrap_or_else(|_| Err(Away::Unreachable("no answer in time".to_owned())))
    }
}

fn connect_within() -> Duration {
    brand::coordination::CONNECT_SECONDS.seconds(1..=300, 3)
}

fn away(error: reqwest::Error) -> Away {
    if error.is_connect() { Away::Unreachable(error.to_string()) } else { Away::Broken(error.to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lease_outlives_its_renewals() {
        let timing = Timing::of("15", "3").expect("timing");
        assert_eq!((timing.lease_ms(), timing.renew), (15_000, Duration::from_secs(3)));
        for (lease, renew) in [("3", "3"), ("0", "1"), ("15", "0"), ("bad", "3"), ("15", "bad")] {
            assert!(Timing::of(lease, renew).is_err(), "{lease} {renew}");
        }
    }
}
