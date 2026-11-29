use domain::billing::Basis;
use domain::{Language, ModelProvider};
use serde_json::{Value, json};

use super::provider;
use crate::model::http::Sent;
use crate::model::{BlockingTurn, CancellationToken, Reply};
use crate::providers::testing::{client, client_with, header, request};
use crate::Config;

const CLAUDE: &str = "claude-subscription";
const CHATGPT: &str = "openai-subscription";
const ANTIGRAVITY: &str = "antigravity-subscription";
const GEMINI: &str = "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"hello\"}]},\"finishReason\":\"STOP\"}],\"responseId\":\"r1\"}\n\n";
const MESSAGES: &str = include_str!("../../../tests/fixtures/messages_tool_use.sse");
const RESPONSES: &str = include_str!("../../../tests/fixtures/responses_tool_use.sse");

fn pasted(id: &'static str, key: &str) -> Config {
    provider(id).pasted("api_key", &json!({ "key": key })).unwrap_or_else(|error| panic!("{id}: {error}"))
}

fn keyed_turn(id: &'static str, key: &str, answer: &str) -> (Sent, Value, Reply) {
    let credentials = serde_json::to_string(&pasted(id, key)).unwrap_or_else(|error| panic!("{error}"));
    let (client, http) = client_with(ModelProvider::new(id), credentials, [(200, answer.to_owned())]);
    let reply = client
        .turn_blocking(&request(&format!("{id}:model-1")), &mut |_| {}, &CancellationToken::new())
        .unwrap_or_else(|error| panic!("{error}"));
    let sent = http.sent().remove(0);
    let body = serde_json::from_str(&sent.body).unwrap_or_else(|error| panic!("{error}"));
    (sent, body, reply)
}

#[test]
fn each_vendor_with_a_public_api_declares_an_api_key_way_held_by_a_service() {
    for id in [CLAUDE, CHATGPT, ANTIGRAVITY, "grok-subscription"] {
        let ways = provider(id).ways(Language::Spanish);
        assert_eq!((ways[0]["key"].as_str(), ways[0]["holder"].as_str()), (Some("api_key"), Some("service")), "{id}");
        assert_eq!(ways[0]["fields"][0]["secret"], true, "{id}");
        let config = pasted(id, " key-1 ");
        assert_eq!((config.method.as_str(), config.api_key.as_str()), ("api_key", "key-1"), "{id}");
        assert!(config.validate(provider(id)).is_ok(), "{id}");
        assert!(!config.needs_refresh(provider(id), true), "{id}");
        assert!(provider(id).limits(&config).is_none(), "{id}");
        assert_eq!(crate::ways::basis(provider(id), &config), Basis::Api, "{id}");
        assert!(provider(id).pasted("api_key", &json!({ "key": "a b" })).is_err(), "{id}");
        assert!(provider(id).pasted("other", &json!({ "key": "k" })).is_err(), "{id}");
    }
}

#[test]
fn an_anthropic_api_key_speaks_the_messages_api_without_the_subscription_headers() {
    let (sent, body, reply) = keyed_turn(CLAUDE, "sk-ant-api03-1", MESSAGES);
    assert_eq!(sent.url, "https://api.anthropic.com/v1/messages");
    assert_eq!(header(&sent, "authorization").as_deref(), Some("Bearer sk-ant-api03-1"));
    assert_eq!(header(&sent, "anthropic-version").as_deref(), Some(brand::claude::API_VERSION));
    for absent in ["x-api-key", "anthropic-beta", "x-app", "anthropic-workspace-id"] {
        assert_eq!(header(&sent, absent), None, "{absent}");
    }
    let system = body["system"].to_string();
    assert!(!system.contains("Claude Code") && system.contains("Help the user."), "{system}");
    assert_eq!(reply.basis, Some(Basis::Api));
}

#[test]
fn an_openai_api_key_speaks_the_public_responses_api_without_the_codex_headers() {
    let (sent, body, reply) = keyed_turn(CHATGPT, "sk-proj-1", RESPONSES);
    assert_eq!(sent.url, "https://api.openai.com/v1/responses");
    assert_eq!(header(&sent, "authorization").as_deref(), Some("Bearer sk-proj-1"));
    for absent in ["chatgpt-account-id", "originator", "openai-beta"] {
        assert_eq!(header(&sent, absent), None, "{absent}");
    }
    let instructions = body["instructions"].as_str().unwrap_or_default();
    assert!(!instructions.contains("Codex") && instructions.contains("Help the user."), "{instructions}");
    assert_eq!(body["model"], "model-1");
    assert_eq!(reply.basis, Some(Basis::Api));
}

#[test]
fn a_subscription_turn_keeps_the_subscription_basis() {
    let (client, _) = client(ModelProvider::new(CLAUDE), [(200, MESSAGES.to_owned())]);
    let reply = client
        .turn_blocking(&request(&format!("{CLAUDE}:model-1")), &mut |_| {}, &CancellationToken::new())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(reply.basis, Some(Basis::Subscription));
}

#[test]
fn each_api_key_lists_the_vendor_s_models() {
    let claude = pasted(CLAUDE, "sk-ant-api03-1");
    let call = provider(CLAUDE).catalog(&claude, "");
    assert_eq!(call.url, "https://api.anthropic.com/v1/models?limit=1000");
    assert!(call.headers.contains(&("authorization".to_owned(), "Bearer sk-ant-api03-1".to_owned())));
    let scoped = provider(CLAUDE).pasted("api_key", &json!({ "key": "sk-ant-admin-1", "workspace": " wrkspc_1 " }));
    let scoped = scoped.unwrap_or_else(|error| panic!("{error}"));
    assert!(scoped.headers(provider(CLAUDE)).contains(&("anthropic-workspace-id".into(), "wrkspc_1".into())));
    let openai = pasted(CHATGPT, "sk-proj-1");
    let call = provider(CHATGPT).catalog(&openai, "");
    assert_eq!(call.url, "https://api.openai.com/v1/models");
    assert!(call.headers.contains(&("authorization".to_owned(), "Bearer sk-proj-1".to_owned())));
    let listed = json!({ "object": "list", "data": [
        { "id": "gpt-6" }, { "id": "o4-mini" }, { "id": "text-embedding-3-large" },
        { "id": "gpt-realtime" }, { "id": "dall-e-3" }, { "id": "gpt-image-1" }
    ] });
    let page = provider(CHATGPT).page(&openai, &listed).unwrap_or_else(|error| panic!("{error}"));
    let ids: Vec<&str> = page.models.iter().map(|model| model.id.rsplit(':').next().unwrap_or_default()).collect();
    assert_eq!(ids, ["gpt-6", "o4-mini"]);
    let subscription = Config { auth: Some(crate::Tokens::bearer("a")), ..Config::default() };
    assert!(provider(CHATGPT).page(&subscription, &listed).is_err(), "the subscription reads its own shape");
}

#[test]
fn a_subscription_turn_of_claude_keeps_its_own_version_and_oauth_headers() {
    let (client, http) = client(ModelProvider::new(CLAUDE), [(200, MESSAGES.to_owned())]);
    client
        .turn_blocking(&request(&format!("{CLAUDE}:model-1")), &mut |_| {}, &CancellationToken::new())
        .unwrap_or_else(|error| panic!("{error}"));
    let sent = http.sent().remove(0);
    assert_eq!(header(&sent, "anthropic-version").as_deref(), Some(brand::claude::SUBSCRIPTION_API_VERSION));
    assert_eq!(header(&sent, "authorization").as_deref(), Some("Bearer access-1"));
    assert!(header(&sent, "anthropic-beta").is_some());
}

#[test]
fn a_gemini_api_key_streams_from_the_model_s_own_path_with_the_bare_request() {
    let (sent, body, reply) = keyed_turn(ANTIGRAVITY, "AIza-1", GEMINI);
    assert_eq!(sent.url, "https://generativelanguage.googleapis.com/v1beta/models/model-1:streamGenerateContent?alt=sse");
    assert_eq!(header(&sent, "x-goog-api-key").as_deref(), Some("AIza-1"));
    assert_eq!(header(&sent, "authorization"), None);
    for absent in ["project", "model", "request", "requestId", "userAgent", "requestType", "sessionId"] {
        assert!(body.get(absent).is_none(), "{absent}: {body}");
    }
    assert!(body["contents"].is_array() && body["generationConfig"].is_object(), "{body}");
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "Help the user.");
    assert_eq!(reply.basis, Some(Basis::Api));
}

#[test]
fn a_gemini_api_key_lists_the_gemini_models_page_by_page() {
    let gemini = pasted(ANTIGRAVITY, "AIza-1");
    let first = provider(ANTIGRAVITY).catalog(&gemini, "");
    assert_eq!(first.url, "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000");
    assert!(first.headers.contains(&("x-goog-api-key".to_owned(), "AIza-1".to_owned())));
    let next = provider(ANTIGRAVITY).catalog(&gemini, "t 2");
    assert_eq!(next.url, "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000&pageToken=t%202");
    let stream = ["generateContent", "streamGenerateContent"];
    let listed = json!({ "models": [
        { "name": "models/gemini-4-neon", "displayName": "Gemini 4 Neon", "inputTokenLimit": 1_048_576,
          "outputTokenLimit": 65_536, "thinking": true, "supportedGenerationMethods": stream },
        { "name": "models/gemini-embedding-2", "supportedGenerationMethods": ["embedContent"] },
        { "name": "models/gemini-3.1-flash-lite-image", "supportedGenerationMethods": stream },
        { "name": "models/gemma-4", "supportedGenerationMethods": stream }
    ], "nextPageToken": "t2" });
    let page = provider(ANTIGRAVITY).page(&gemini, &listed).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(page.next.as_deref(), Some("t2"));
    let found: Vec<(String, Option<u64>)> = page.models.iter().map(|model| (model.label.clone(), model.window)).collect();
    assert_eq!(found, [("Gemini 4 Neon".to_owned(), Some(1_048_576))]);
    assert!(page.models[0].id.ends_with(":gemini-4-neon"), "{}", page.models[0].id);
    let none = crate::catalog::collect(provider(ANTIGRAVITY), &gemini, |_| Ok::<_, crate::ProviderError>(json!({ "models": [] })));
    assert_eq!(none.map(|models| models.len()), Ok(0), "a key offers no subscription fallback list");
}

#[test]
fn a_key_kept_before_ways_had_a_method_is_still_read_as_the_provider_s_only_way() {
    let legacy = Config { api_key: "xai-1".into(), ..pasted("grok-subscription", "xai-1") };
    let legacy = Config { method: String::new(), ..legacy };
    assert_eq!(crate::ways::method_of(provider("grok-subscription"), &legacy), "api_key");
    assert_eq!(crate::ways::basis(provider("grok-subscription"), &legacy), Basis::Api);
    let subscription = Config { auth: Some(crate::Tokens::bearer("a")), ..Config::default() };
    assert_eq!(crate::ways::method_of(provider(CLAUDE), &subscription), "");
    assert_eq!(crate::ways::holder(provider(CLAUDE), ""), crate::ways::PERSON);
    assert_eq!(crate::ways::basis(provider(CLAUDE), &subscription), Basis::Subscription);
}
