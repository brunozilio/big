use std::sync::{Arc, Mutex};

use agent_engine::{AgentEngine, EngineError, EventSink, RunHandle};
use domain::memory::MemoryBrief;
use domain::{EngineEvent, ModelOption, PromptRequest, RunId};
use platform::sync::Locked;

use crate::catalog::Listing;
use crate::services::LocalServices;

pub type Watcher = Arc<dyn Fn(RunId, &EngineEvent) + Send + Sync>;

pub struct KeyedEngine {
    services: LocalServices,
    known: Mutex<Vec<ModelOption>>,
    watcher: Option<Watcher>,
}

impl std::fmt::Debug for KeyedEngine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("KeyedEngine").finish_non_exhaustive()
    }
}

impl KeyedEngine {
    pub fn new(services: LocalServices) -> KeyedEngine {
        KeyedEngine { services, known: Mutex::default(), watcher: None }
    }

    #[must_use]
    pub fn watched(mut self, watcher: Watcher) -> KeyedEngine {
        self.watcher = Some(watcher);
        self
    }

    pub fn remembered(&self) -> Vec<ModelOption> {
        self.known.locked().clone()
    }

    pub fn remember(&self, models: Vec<ModelOption>) {
        *self.known.locked() = models;
    }
}

struct Listed {
    listing: Option<Listing>,
    ending: crate::prepare::Ending,
    inner: Arc<dyn EventSink>,
    watcher: Option<Watcher>,
}

impl EventSink for Listed {
    fn emit(&self, run: RunId, event: EngineEvent) {
        if let Some(listing) = &self.listing {
            listing.observe(&event);
        }
        for finished in self.ending.observe(&event) {
            tracing::debug!(%run, ?finished, "an agent run finished its features");
        }
        if let Some(watcher) = &self.watcher {
            watcher(run, &event);
        }
        self.inner.emit(run, event);
    }
}

impl AgentEngine for KeyedEngine {
    fn models(&self) -> Vec<ModelOption> {
        let known = self.known.locked().clone();
        if known.is_empty() { self.services.engine.models() } else { known }
    }

    fn unheard(&self, session: &str) -> Vec<domain::said::Said> {
        self.services.engine.unheard(session)
    }

    fn start(
        &self,
        run: RunId,
        request: &PromptRequest,
        sink: Arc<dyn EventSink>,
    ) -> Result<Box<dyn RunHandle>, EngineError> {
        let mut request = request.clone();
        if request.host.memory.is_none() {
            request.host.memory = Some(MemoryBrief::new(None));
        }
        let client = request.host.credentials.client;
        let prepared = crate::prepare::prepare(&self.services, client, run, &request);
        let listing = Listing::of(&self.services, &prepared.request);
        let watcher = self.watcher.clone();
        let sink = Arc::new(Listed { listing, ending: prepared.ending, inner: sink, watcher });
        self.services.engine.start(run, &prepared.request, sink)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use agent_engine::fake::FakeEngine;

    use super::*;

    #[test]
    fn a_run_carries_the_connected_key_and_is_listed_in_the_catalog() {
        llm_providers::testing::install();
        let model = ModelOption::new("m", "M").served_by(domain::ModelProvider::new("keyed"));
        let engine = FakeEngine::new(vec![model.clone()], Vec::new());
        let services = LocalServices::with_engine(Arc::new(engine.clone()));
        services.providers.connect(domain::ModelProvider::new("keyed"), "sk-proj-0123456789abcd");
        let keyed = KeyedEngine::new(services.clone());
        keyed.remember(vec![model.clone()]);
        assert_eq!(keyed.models(), vec![model.clone()]);
        let mut request = PromptRequest::plain(Path::new("/work").to_path_buf(), "oi", model);
        request.host.credentials.client = 7;
        let sink: Arc<dyn EventSink> = Arc::new(|_: RunId, _: EngineEvent| {});
        let started = keyed.start(RunId::new(), &request, sink);
        assert!(started.is_ok());
        let sent = engine.requests();
        assert!(sent.iter().any(|sent| sent.host.credentials.model.is_some()), "the key went with the run");
        assert!(sent.iter().all(|sent| sent.host.credentials.client == 7), "the run keeps the client it was given");
        assert!(sent.iter().all(|sent| sent.host.credentials.mcp_tokens.is_some()), "the run carries its MCP tokens");
    }

    #[test]
    fn a_watcher_sees_every_event_the_run_emits() {
        let model = ModelOption::new("m", "M");
        let engine = FakeEngine::new(vec![model.clone()], vec![EngineEvent::TextDelta("oi".into())]);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        let watcher: Watcher = Arc::new(move |_, event: &EngineEvent| kept.locked().push(event.clone()));
        let keyed = KeyedEngine::new(LocalServices::with_engine(Arc::new(engine))).watched(watcher);
        let request = PromptRequest::plain(Path::new("/work").to_path_buf(), "oi", model);
        let sink: Arc<dyn EventSink> = Arc::new(|_: RunId, _: EngineEvent| {});
        assert!(keyed.start(RunId::new(), &request, sink).is_ok());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while seen.locked().is_empty() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(seen.locked().contains(&EngineEvent::TextDelta("oi".into())), "{:?}", seen.locked());
    }

    #[test]
    fn every_run_gets_the_connected_mcp_servers_as_they_are_now() {
        let engine = FakeEngine::new(Vec::new(), Vec::new());
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&asked);
        let connected = crate::ConnectedMcp::new(move |_| {
            let n = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            domain::mcp::RemoteMcp::named("Linear", "https://linear.test/mcp", &format!("t{n}")).into_iter().collect()
        });
        let services = LocalServices::with_engine(Arc::new(engine.clone())).with_connected_mcp(connected);
        let keyed = KeyedEngine::new(services);
        let request = PromptRequest::plain(Path::new("/work").to_path_buf(), "oi", ModelOption::new("m", "M"));
        let sink: Arc<dyn EventSink> = Arc::new(|_: RunId, _: EngineEvent| {});
        for _ in 0..2 {
            assert!(keyed.start(RunId::new(), &request, Arc::clone(&sink)).is_ok());
        }
        let tokens: Vec<Option<String>> = engine
            .requests()
            .iter()
            .flat_map(|sent| sent.host.credentials.remote_mcp.iter().map(|remote| remote.token.clone()))
            .collect();
        assert_eq!(tokens, [Some("t0".to_owned()), Some("t1".to_owned())]);
    }
}
