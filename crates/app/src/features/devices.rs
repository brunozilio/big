use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use agent_engine::ApiSource;
use agent_engine::mcp::devices::{Reach, declared, server};
use agent_engine::model::{BlockingTurn, TurnRequest};
use agent_engine::transcript::Message;
use domain::model_roles::Feature;
use domain::{Effort, PromptRequest, RunId};

use crate::ModelAsk;
use crate::engine::ProviderApis;
use crate::features::context::{Context, Finish};

const ANSWER_TOKENS: u32 = 2000;

pub fn prepare(context: &Context<'_>, run: RunId, request: PromptRequest) -> (PromptRequest, Option<Finish>) {
    let Some(relay) = context.services.device_mcp.relay() else { return (request, None) };
    let declared = declared();
    if declared.is_empty() {
        return (request, None);
    }
    let session = request.session.resume.as_ref().map_or_else(|| run.to_string(), |resumed| resumed.0.clone());
    let mut roots: Vec<PathBuf> =
        std::iter::once(request.session.cwd.clone()).chain(request.session.add_dirs.iter().cloned()).collect();
    roots.extend(relay.shared());
    let reach = Reach { session, roots, cwd: request.session.cwd.clone(), ask: asker(&request) };
    let mut request = request;
    for device in &declared {
        if let Some(server) = server(relay, device, &reach) {
            request.host.credentials.mcp.push(server);
        }
    }
    (request, None)
}

fn apis() -> &'static ProviderApis {
    static APIS: OnceLock<ProviderApis> = OnceLock::new();
    APIS.get_or_init(|| ProviderApis::new(Arc::new(agent_engine::model::http::NetHttp)))
}

fn asker(request: &PromptRequest) -> Option<ModelAsk> {
    request.host.credentials.model.as_ref()?;
    let request = request.clone();
    Some(Arc::new(move |system: &str, prompt: &str| ask_small(apis(), &request, system, prompt)))
}

fn ask_small(apis: &ProviderApis, request: &PromptRequest, system: &str, prompt: &str) -> Option<String> {
    let api = apis.api(request).ok()?;
    let model = &request.session.model;
    let tiers = agent_engine::tiers::current();
    let roles = agent_engine::chore_roles(&tiers, request);
    let asked = agent_engine::Chore { tiers: &tiers, roles: &roles, feature: Some(Feature::DeviceTools) };
    let small = agent_engine::pick_small_model(model, &asked, &apis.catalog(request));
    let turn = TurnRequest {
        model: small.model.unwrap_or_else(|| model.id.clone()),
        system: system.to_owned(),
        messages: vec![Message::user(prompt)],
        tools: Vec::new(),
        effort: Effort::Low,
        max_tokens: ANSWER_TOKENS,
        intent: agent_engine::model::Intent::ONCE,
    };
    let stop = platform::Stop::new();
    match api.turn_blocking(&turn, &mut |_| {}, stop.token()) {
        Ok(reply) => Some(reply.message.text()),
        Err(error) => {
            tracing::warn!(%error, "a device tool could not ask a model");
            None
        }
    }
}


#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::{Value, json};

    use super::*;
    use crate::DeviceMcp;
    use crate::features::context::testing;

    #[derive(Debug)]
    struct Silent;

    impl domain::devices::DeviceRelay for Silent {
        fn call(&self, _: &str, _: &str, _: Value) -> Result<Value, String> {
            Err("silent".into())
        }
        fn list(&self, _: &str, _: &str) -> Vec<Value> {
            Vec::new()
        }
        fn choose(&self, _: &str, _: &str, _: &str) -> Result<Value, String> {
            Err("silent".into())
        }
        fn pair(&self, _: &str, _: &str) -> Result<Value, String> {
            Err("silent".into())
        }
        fn upload(&self, _: &[String], _: &[PathBuf]) -> Result<Value, String> {
            Ok(json!([]))
        }
        fn save(&self, _: &str, _: &str) -> Result<String, String> {
            Err("silent".into())
        }
        fn remember(&self, _: &str, _: &str, _: Value) {}
        fn recall(&self, _: &str, _: &str) -> Value {
            Value::Null
        }
        fn shared(&self) -> Vec<PathBuf> {
            Vec::new()
        }
    }

    fn request() -> PromptRequest {
        PromptRequest::plain("/repo".into(), "Look", domain::ModelOption::new("opus", "Opus"))
    }

    #[test]
    fn without_a_relay_or_a_declared_device_the_run_gets_no_device_server() {
        let services = testing::services(None);
        let (prepared, finish) = prepare(&Context { services: &services }, RunId::new(), request());
        assert!(finish.is_none() && prepared.host.credentials.mcp.is_empty());
        let services = testing::services(None).with_device_mcp(DeviceMcp::new(Arc::new(Silent)));
        let (prepared, _) = prepare(&Context { services: &services }, RunId::new(), request());
        assert!(prepared.host.credentials.mcp.is_empty());
    }

    fn asked_model(settings: &str, roles: &[(&str, &str)]) -> String {
        use agent_engine::model::http::ScriptedHttp;
        llm_providers::testing::install();
        let home = tempfile::tempdir().expect("home");
        std::fs::create_dir_all(home.path().join(brand::DIR)).expect("folder");
        std::fs::write(home.path().join(brand::DIR).join("settings.json"), settings).expect("settings");
        let repo = tempfile::tempdir().expect("repo");
        let session = domain::ModelOption::new("m", "M").served_by(domain::ModelProvider::new("keyed"));
        let mut request = PromptRequest::plain(repo.path().into(), "Look", session);
        request.host.credentials.model = Some(domain::provider::ProviderKey::new("k"));
        request.host.extensions.get_or_insert_with(Default::default).home = Some(home.path().into());
        for (role, model) in roles {
            request.session.roles.set(role, Some((*model).to_owned()));
        }
        let listed = r#"{"data":[{"id":"m"},{"id":"group"},{"id":"apart"}]}"#.to_owned();
        let http = Arc::new(ScriptedHttp::new([(200, listed), (400, "{}".to_owned())]));
        ask_small(&ProviderApis::new(http.clone()), &request, "s", "p");
        let sent = http.sent();
        let body: Value = serde_json::from_str(&sent[1].body).expect("body");
        body["model"].as_str().unwrap_or_default().to_owned()
    }

    #[test]
    fn a_device_s_tools_ask_their_own_purpose_s_model_then_the_group_s_then_the_session_s() {
        let settings = r#"{"models":{"device-tools":"apart","background":"group"}}"#;
        assert_eq!(asked_model(settings, &[]), "apart");
        assert_eq!(asked_model(r#"{"models":{"background":"group","title":"apart"}}"#, &[]), "group");
        assert_eq!(asked_model("{}", &[("small", "group")]), "group");
        assert_eq!(asked_model("{}", &[]), "m");
        assert_eq!(asked_model(r#"{"smallModel":"group"}"#, &[]), "m", "the old key never reached a device's tools");
    }

    #[test]
    fn a_run_without_a_model_key_gets_no_model() {
        assert!(asker(&request()).is_none());
        let mut keyed = request();
        keyed.host.credentials.model = Some(domain::provider::ProviderKey::new("k"));
        assert!(asker(&keyed).is_some());
    }
}
