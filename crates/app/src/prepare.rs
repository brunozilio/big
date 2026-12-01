use std::sync::Mutex;

use domain::memory::scorecard::RunOutcome;
use domain::{EngineEvent, PromptRequest, RunId};
use platform::sync::Locked;

use crate::api::Unsolicited;
use crate::features::context::{Context, Ended, Finish};
use crate::features::trace::export::Watch;
use crate::services::LocalServices;

pub(crate) struct Prepared {
    pub request: PromptRequest,
    pub ending: Ending,
}

pub(crate) struct Ending {
    finishes: Mutex<Vec<Finish>>,
    outcome: Mutex<RunOutcome>,
    exported: Option<Watch>,
    keeping: Option<crate::features::memory::learned::Keeping>,
    learning: Option<crate::features::memory::lesson::Learning>,
    naming: Option<crate::features::browser::Naming>,
}

impl Ending {
    pub fn observe(&self, event: &EngineEvent) -> Vec<Unsolicited> {
        if let Some(exported) = &self.exported {
            exported.observe(event);
        }
        self.outcome.locked().observe(event);
        if let Some(keeping) = &self.keeping {
            keeping.observe(event);
        }
        if let Some(learning) = &self.learning {
            learning.observe(event);
        }
        if let Some(naming) = &self.naming {
            naming.observe(event);
        }
        if !event.is_terminal() {
            return Vec::new();
        }
        let outcome = *self.outcome.locked();
        let finishes = std::mem::take(&mut *self.finishes.locked());
        let session = self.keeping.as_ref().and_then(crate::features::memory::learned::Keeping::session);
        let ended = Ended { outcome: &outcome, session: session.as_ref() };
        finishes.into_iter().filter_map(|finish| finish(ended)).collect()
    }
}

fn as_before(providers: &crate::providers::ModelProviders, request: &mut PromptRequest) {
    let keys = crate::engine::keys_for(providers, &request.session.model);
    let pool = crate::routing::unrouted(&request.session.model, keys);
    let credentials = &mut request.host.credentials;
    credentials.model = pool.first().map(|account| account.key.clone());
    credentials.model_pool = pool;
    let provider = request.session.model.provider;
    let refused = credentials.model.is_none() && providers.refused(provider);
    credentials.model_refusal =
        refused.then(|| crate::providers::gate::refusal(provider, request.session.language.unwrap_or_default()));
}

pub(crate) fn prepare(services: &LocalServices, client: u64, run: RunId, request: &PromptRequest) -> Prepared {
    let providers = &services.providers;
    let mut request = request.clone();
    let applied = crate::routing::apply(providers, &mut request);
    if applied != crate::routing::Applied::All {
        as_before(providers, &mut request);
    }
    if applied == crate::routing::Applied::Nothing {
        request.host.credentials.other_models = crate::engine::other_keys(providers, &request.session.model);
    }
    let credentials = &mut request.host.credentials;
    credentials.client = client;
    credentials.mcp_tokens = Some(services.mcp_auth.for_run());
    credentials.remote_mcp = services.connected_mcp.servers(request.host.owner.as_deref());
    if request.host.ledger.is_none() {
        request.host.ledger.clone_from(&services.ledger);
    }
    if request.host.desk.is_none() {
        request.host.desk.clone_from(&services.desk);
    }
    if request.host.mail.is_none() {
        request.host.mail.clone_from(&services.mail);
    }
    if request.host.application.is_none() {
        request.host.application = services.memories.application_of(&request.session.cwd).map(|found| found.id);
    }
    let request = services.extensions.brief(request, services.home());
    let context = Context { services };
    let (request, finishes) = crate::features::prepare(&context, run, request);
    let exported = services
        .exporter
        .as_ref()
        .map(|exporter| exporter.watch(&request.session.cwd, request.session.resume.as_ref()));
    let keeping = crate::features::memory::learned::Keeping::of(services, &request);
    let learning = crate::features::memory::lesson::Learning::of(services, &request);
    let naming = crate::features::browser::Naming::of(services, run, &request);
    let ending = Ending { finishes: Mutex::new(finishes), outcome: Mutex::default(), exported, keeping, learning, naming };
    Prepared { request, ending }
}
