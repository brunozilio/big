use std::sync::Arc;

use agent_engine::sessions::Sessions;
use domain::redact::Redactor;
use domain::trace::capture::{Keys, Sharing};

use super::export::{Content, Exporter, Otlp, Policy, Secrets, Traced};

pub(crate) fn exporter(sessions: &Arc<dyn Sessions>, secrets: &Redactor) -> Option<Exporter> {
    if Sharing::read(brand::traces::SHARING.get()) == Sharing::Disabled {
        return None;
    }
    let otlp = Otlp::from(brand::traces::OTLP_ENDPOINT.get(), brand::traces::OTLP_HEADERS.get())?;
    let store = Arc::clone(sessions);
    let traced: Traced = Arc::new(move |cwd, id| super::traced(store.as_ref(), cwd, id));
    let exporter = Exporter::start(otlp, traced, Arc::new(agent_engine::model::http::NetHttp))?;
    exporter.capturing(policy(secrets));
    Some(exporter)
}

pub(crate) fn policy(secrets: &Redactor) -> Policy {
    let sharing = Sharing::read(brand::traces::SHARING.get());
    let configured = Keys::configured();
    let keys = configured.shared(sharing);
    let redactor = agent_engine::tools::personal(secrets);
    let revision = domain::trace::capture::revision(configured, sharing, redactor.rules());
    let folder_secrets: Secrets = Arc::new(agent_engine::tools::env_secrets);
    let content = Content::from(keys, brand::traces::CAPTURE_LIMIT.get(), || redactor, folder_secrets);
    Policy { content, usage: keys.usage, revision }
}
