use super::*;
use crate::scripted::ScriptedProvider;

const KEYS: &str = r#"{"api_key":"ak","application_key":"pk"}"#;

async fn datadog(http: FakeHttp) -> Connectors {
    let provider =
        ScriptedProvider::load_in(None, "connectors/datadog/index.ts").unwrap_or_else(|error| panic!("{error}"));
    let store: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::new());
    let keeper =
        TokenKeeper::new(Arc::clone(&store), Arc::new(FakeHttp::new()), Arc::new(FixedClock::at_second(1_000)));
    keeper.keep(&ConnectionId::from("oauth"), &Grant::bearer("at")).await.expect("kept");
    let keys = Grant { method: Some("access_token".into()), ..Grant::bearer(KEYS) };
    keeper.keep(&ConnectionId::from("keys"), &keys).await.expect("kept");
    Connectors::from_providers(vec![Arc::new(provider)], Arc::new(http), keeper)
}

fn kept(id: &str) -> Connection {
    Connection {
        id: ConnectionId::from(id),
        provider: ProviderKey::from("datadog"),
        label: "Datadog".into(),
        account: "Datadog".into(),
        capabilities: vec![Capability::from("mcp"), Capability::from("observability")],
    }
}

fn names(descriptor: &ProviderDescriptor) -> Vec<String> {
    descriptor.actions.iter().map(|action| action.name.clone()).collect()
}

#[tokio::test]
async fn each_sign_in_way_offers_only_its_own_capabilities_and_actions() {
    let hub = datadog(FakeHttp::new()).await;
    let oauth = hub.offered_to(&kept("oauth")).await.expect("offered");
    assert_eq!(oauth.capabilities, [Capability::from("mcp")]);
    assert_eq!(names(&oauth), ["mcp.tools"]);
    let keys = hub.offered_to(&kept("keys")).await.expect("offered");
    assert_eq!(keys.capabilities, [Capability::from("observability")]);
    assert!(
        names(&keys).contains(&"observability.search".to_owned()) && !names(&keys).contains(&"mcp.tools".to_owned())
    );
    let all = hub.descriptor(&ProviderKey::from("datadog")).expect("known");
    assert_eq!(all.capabilities, [Capability::from("mcp"), Capability::from("observability")]);
    assert_eq!(hub.method(&ConnectionId::from("keys")).await.as_deref(), Some("access_token"));
    assert_eq!(hub.method(&ConnectionId::from("oauth")).await, None);
}

#[tokio::test]
async fn an_oauth_connection_does_not_run_the_rest_actions_and_a_service_account_does() {
    let found = r#"{"data":[],"meta":{"page":{}}}"#;
    let http = FakeHttp::new().always(Method::Post, "/api/v2/logs/events/search", 200, found);
    let hub = datadog(http).await;
    let settings = json!({ "site": "datadoghq.com" });
    let refused = hub.call(&kept("oauth"), &settings, "observability.search", &json!({}), "k1").await;
    assert!(refused.is_err_and(|error| error.message.contains("not offered")));
    let ran = hub.call(&kept("keys"), &settings, "observability.search", &json!({}), "k2").await;
    assert_eq!(ran, Ok(json!({ "items": [], "next": "" })));
    let listed = hub.call(&kept("keys"), &settings, "mcp.tools", &json!({}), "k3").await;
    assert!(listed.is_err_and(|error| error.message.contains("not offered")));
}
