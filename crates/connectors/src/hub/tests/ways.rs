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

#[derive(Debug)]
struct TwoWays;

fn guarded() -> domain::operation::Profile {
    use domain::operation::{Kind, Profile, Reversible, Risk};
    Profile::new(vec![Kind::Read], Risk::Low, Reversible::Yes, true, true)
}

#[async_trait]
impl Provider for TwoWays {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            key: ProviderKey::from("two"),
            name: "Two".into(),
            logo: String::new(),
            capabilities: vec![Capability::from("x")],
            auth: AuthSpec::Device(device()),
            actions: vec![ActionSpec::read("x.read", object(&[], &[]), json!({}), looked())],
        }
    }

    async fn call(&self, _: &dyn Http, creds: &Credentials, _: &str, _: &Value, _: &str) -> Result<Value, ActionError> {
        Ok(json!({ "method": creds.method }))
    }

    async fn accounts(&self, _: &dyn Http, _: &Credentials) -> Result<Vec<AccountOption>, ActionError> {
        Ok(Vec::new())
    }

    fn offered(&self, method: Option<&str>) -> Option<crate::descriptor::Offered> {
        let spec = match method {
            Some("token") => ActionSpec::read("x.read", object(&[("cycle", "string")], &[]), json!({}), guarded()),
            _ => ActionSpec::read("x.read", object(&[], &[]), json!({}), looked()),
        };
        Some(crate::descriptor::Offered { capabilities: vec![Capability::from("x")], actions: vec![spec] })
    }
}

async fn two() -> Connectors {
    let store: Arc<dyn TokenStore> = Arc::new(MemoryTokenStore::new());
    let keeper =
        TokenKeeper::new(Arc::clone(&store), Arc::new(FakeHttp::new()), Arc::new(FixedClock::at_second(1_000)));
    keeper.keep(&ConnectionId::from("main"), &Grant::bearer("at")).await.expect("kept");
    let token = Grant { method: Some("token".into()), ..Grant::bearer("tk") };
    keeper.keep(&ConnectionId::from("token"), &token).await.expect("kept");
    Connectors::from_providers(vec![Arc::new(TwoWays)], Arc::new(FakeHttp::new()), keeper)
}

fn of_two(id: &str) -> Connection {
    Connection {
        id: ConnectionId::from(id),
        provider: ProviderKey::from("two"),
        label: String::new(),
        account: String::new(),
        capabilities: vec![Capability::from("x")],
    }
}

#[tokio::test]
async fn the_same_action_follows_the_schema_and_labels_of_the_way_the_connection_used() {
    let hub = two().await;
    let missing = hub.call(&of_two("token"), &json!({}), "x.read", &json!({}), "k1").await;
    assert!(missing.is_err_and(|error| error.message.contains("cycle")));
    let ran = hub.call(&of_two("token"), &json!({}), "x.read", &json!({ "cycle": "c" }), "k2").await;
    assert_eq!(ran, Ok(json!({ "method": "token" })));
    assert_eq!(hub.call(&of_two("main"), &json!({}), "x.read", &json!({}), "k3").await, Ok(json!({ "method": null })));
    let known = domain::redact::Known::default();
    let token = hub.labelled(&of_two("token"), "x.read", json!({}), &known).await;
    assert!(token.read.sensitive && token.read.trust == domain::label::Trust::External);
    let main = hub.labelled(&of_two("main"), "x.read", json!({}), &known).await;
    assert!(!main.read.sensitive && main.read.trust == domain::label::Trust::System);
}
