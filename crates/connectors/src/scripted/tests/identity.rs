use domain::Language;
use serde_json::{Value, json};

use super::{ScriptedProvider, creds, installed, loaded, now};
use crate::descriptor::AuthSpec;
use crate::http::{FakeHttp, HttpRequest, HttpResponse, Method};
use crate::oauth::{Grant, Loopback, RegisteredClient};
use crate::provider::Provider;

const SERVER: &str = "https://tools.test/mcp";
const RESOURCE: &str = r#"{"resource":"https://tools.test/mcp","authorization_servers":["https://auth.tools.test"]}"#;
const AUTH: &str = r#"{"authorization_endpoint":"https://auth.tools.test/authorize","token_endpoint":"https://auth.tools.test/token","registration_endpoint":"https://auth.tools.test/register"}"#;

const PLAIN: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
import { fetchJson } from "sdk/connectors/index.ts";
const server = "https://tools.test/mcp";
export function provider() {
  return { schema_version: 2, name: "Plain", capabilities: ["notes"], auth: { kind: "loopback" },
    actions: [read("notes.list", object([]), object([]), looks()), read("notes.own", object([]), object([]), looks())] };
}
export const signIn = {
  begin: ({ port }, ctx) => ctx.oauth.mcp.begin({ server, port }),
  exchange: ({ authorization, code, now }, ctx) => ctx.oauth.mcp.exchange({ server, authorization, code, now }),
  refresh: ({ grant, now }, ctx) => ctx.oauth.mcp.refresh({ server, grant, now }),
};
export function call({ action, creds }, ctx) {
  if (action === "notes.own") return fetchJson(ctx, { url: "https://notes.test/own", headers: { "User-Agent": "Own/1" } });
  return { tools: ctx.mcp.tools({ url: server, token: creds.token }), notes: fetchJson(ctx, { url: "https://notes.test/all" }) };
}
"#;

const DECLARED: &str = r#"
export const identity = { userAgent: "Other/2 (x)", oauthClientName: "Other", mcpClient: { name: "other-mcp", version: "2.1" } };
"#;

fn provider(name: &str, more: &str) -> ScriptedProvider {
    installed(name, &format!("{PLAIN}{more}")).1.unwrap_or_else(|error| panic!("{error}"))
}

fn reached(http: FakeHttp) -> FakeHttp {
    let answer = HttpResponse::new(200, r#"{"jsonrpc":"2.0","id":1,"result":{}}"#).with_header("mcp-session-id", "s1");
    let tools = r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}"#;
    http.respond(Method::Post, "/mcp", answer)
        .once(Method::Post, "/mcp", 202, "")
        .once(Method::Post, "/mcp", 200, tools)
        .once(Method::Get, "/all", 200, "{}")
}

fn discovered() -> FakeHttp {
    FakeHttp::new()
        .once(Method::Get, "/.well-known/oauth-protected-resource/mcp", 200, RESOURCE)
        .once(Method::Get, "/.well-known/oauth-authorization-server", 200, AUTH)
        .once(Method::Post, "/register", 201, r#"{"client_id":"dyn1"}"#)
        .once(Method::Post, "/token", 200, r#"{"access_token":"at","refresh_token":"rt","expires_in":3600}"#)
        .once(Method::Post, "/token", 200, r#"{"access_token":"at2","expires_in":3600}"#)
}

fn loopback(provider: &ScriptedProvider) -> Loopback {
    let AuthSpec::Loopback(sign_in) = provider.descriptor().auth else { panic!("not loopback") };
    sign_in
}

fn agents(sent: &[HttpRequest]) -> Vec<Option<&str>> {
    sent.iter().map(|request| request.header_value("user-agent")).collect()
}

async fn listed(provider: &ScriptedProvider) -> Vec<HttpRequest> {
    let http = reached(FakeHttp::new());
    let answer = provider.call(&http, &creds("at", json!({})), "notes.list", &json!({}), "k").await;
    assert_eq!(answer, Ok(json!({ "tools": [], "notes": {} })));
    http.sent()
}

fn introduced(sent: &[HttpRequest]) -> Value {
    sent[0].body_json()["params"]["clientInfo"].clone()
}

fn product() -> Value {
    json!({ "name": brand::NAME, "version": brand::VERSION })
}

#[tokio::test]
async fn a_connector_that_declares_nothing_is_the_product_in_calls_registration_and_handshake() {
    let plain = provider("plain", "");
    let sent = listed(&plain).await;
    assert_eq!(introduced(&sent), product());
    assert!(agents(&sent).iter().all(Option::is_none), "the client's own user agent, the product's, is left in place");
    let http = discovered();
    let started = loopback(&plain).0.begin(&http, 1).await;
    assert!(started.is_ok(), "{started:?}");
    assert_eq!(http.sent_to(Method::Post, "/register")[0].body_json()["client_name"], brand::NAME);
}

#[tokio::test]
async fn a_declared_identity_goes_in_every_request_the_registration_and_the_handshake() {
    let other = provider("other", DECLARED);
    let sent = listed(&other).await;
    assert_eq!(introduced(&sent), json!({ "name": "other-mcp", "version": "2.1" }));
    assert!(agents(&sent).iter().all(|agent| *agent == Some("Other/2 (x)")), "{:?}", agents(&sent));
    let http = discovered();
    let started = loopback(&other).0.begin(&http, 1).await;
    assert!(started.is_ok(), "{started:?}");
    assert_eq!(http.sent_to(Method::Post, "/register")[0].body_json()["client_name"], "Other");
    let sent = http.sent();
    assert!(agents(&sent).iter().all(|agent| *agent == Some("Other/2 (x)")), "discovery too: {:?}", agents(&sent));
}

#[tokio::test]
async fn one_connector_s_identity_never_reaches_another_s_requests() {
    let (other, plain) = (provider("other", DECLARED), provider("plain", ""));
    listed(&other).await;
    let sent = listed(&plain).await;
    assert_eq!(introduced(&sent), product());
    assert!(agents(&sent).iter().all(Option::is_none));
}

#[tokio::test]
async fn a_header_the_request_gives_wins_over_the_identity() {
    let http = FakeHttp::new().once(Method::Get, "/own", 200, "{}");
    let answer = provider("other", DECLARED).call(&http, &creds("at", json!({})), "notes.own", &json!({}), "k").await;
    assert_eq!(answer, Ok(json!({})));
    assert_eq!(agents(&http.sent()), [Some("Own/1")]);
}

#[tokio::test]
async fn a_connection_registered_under_another_name_renews_with_its_own_client_and_registers_nothing() {
    let registered = RegisteredClient { client_id: "before".into(), client_secret: String::new() };
    let grant = Grant {
        refresh_token: Some("rt".into()),
        client: Some(registered.clone()),
        extra: json!({ "token_endpoint": "https://auth.tools.test/token" }),
        ..Grant::bearer("old")
    };
    for more in ["", DECLARED] {
        let http = FakeHttp::new().once(Method::Post, "/token", 200, r#"{"access_token":"new","expires_in":3600}"#);
        let fresh = loopback(&provider("renewed", more)).0.refresh(&http, &grant, now()).await;
        let Ok(fresh) = fresh else { panic!("{fresh:?}") };
        assert_eq!((fresh.access_token.as_str(), fresh.client.as_ref()), ("new", Some(&registered)));
        assert_eq!(http.sent().len(), 1, "no discovery and no registration");
        assert!(http.sent()[0].body_text().contains("client_id=before"));
    }
}

#[tokio::test]
async fn an_identity_read_from_the_configuration_is_asked_with_the_settings() {
    let more = "export const identity = ({ settings }, ctx) => ({ userAgent: `${ctx.brand.NAME} ${settings.region ?? 'none'}` });";
    let asked = provider("asked", more);
    let http = FakeHttp::new().once(Method::Get, "/own", 200, "{}").once(Method::Get, "/own", 200, "{}");
    let region = json!({ "region": "eu" });
    assert_eq!(asked.identity(&region).map(|identity| identity.user_agent()), Ok(format!("{} eu", brand::NAME)));
    assert_eq!(asked.identity(&json!({})).map(|identity| identity.user_agent()), Ok(format!("{} none", brand::NAME)));
    assert!(asked.call(&http, &creds("at", region), "notes.own", &json!({}), "k").await.is_ok());
}

#[test]
fn an_identity_that_does_not_read_keeps_the_connector_from_loading() {
    let (_folder, refused) = installed("broken", &format!("{PLAIN}export const identity = {{ browser: 'x' }};"));
    assert!(refused.err().is_some_and(|error| error.contains("client identity")));
}

#[tokio::test]
async fn a_device_sign_in_carries_the_declared_identity() {
    let source = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
export const identity = { userAgent: "Other/2" };
export function provider() {
  const auth = { kind: "device", client_id: "c1", device_endpoint: "https://auth.test/code", token_endpoint: "https://auth.test/token" };
  return { schema_version: 2, name: "Dev", capabilities: ["notes"], auth, actions: [read("notes.list", object([]), object([]), looks())] };
}
export function call() { return null; }
"#;
    let device = installed("device", source).1.unwrap_or_else(|error| panic!("{error}"));
    let AuthSpec::Steps(sign_in) = device.descriptor().auth else { panic!("not steps") };
    let http = FakeHttp::new()
        .once(Method::Post, "/code", 200, r#"{"device_code":"d","user_code":"U","verification_uri":"https://auth.test/go"}"#)
        .once(Method::Post, "/token", 200, r#"{"access_token":"at","refresh_token":"rt"}"#)
        .once(Method::Post, "/token", 200, r#"{"access_token":"at2"}"#);
    let started = sign_in.0.start(&http, &json!({}), Language::English).await;
    let Ok(started) = started else { panic!("{started:?}") };
    assert!(sign_in.0.poll(&http, &started, now()).await.is_ok());
    let held = Grant { refresh_token: Some("rt".into()), ..Grant::bearer("at") };
    assert_eq!(sign_in.0.refresh(&http, &held, now()).await.map(|grant| grant.access_token), Ok("at2".to_owned()));
    assert_eq!(agents(&http.sent()), [Some("Other/2"); 3]);
}

fn entered(fields: Value) -> Loopback {
    let generic = loopback(&loaded("mcp"));
    generic.entered(&fields, Language::English).unwrap_or_else(|error| panic!("{error}"))
}

#[tokio::test]
async fn a_custom_server_is_reached_with_the_identity_its_connection_gives() {
    let http = discovered();
    let fields = json!({ "url": SERVER, "label": "Tools", "client_name": " Other ", "user_agent": "Other/2" });
    let chosen = entered(fields);
    let Ok(started) = chosen.0.begin(&http, 1).await else { panic!("not started") };
    assert_eq!(http.sent_to(Method::Post, "/register")[0].body_json()["client_name"], "Other");
    let Ok(grant) = chosen.finish(&http, &started, &started.state, "c1", now()).await else { panic!("no grant") };
    let fresh = loopback(&loaded("mcp")).0.refresh(&http, &grant, now()).await;
    assert!(fresh.is_ok(), "{fresh:?}");
    let sent = http.sent();
    assert!(agents(&sent).iter().all(|agent| *agent == Some("Other/2")), "renewals too: {:?}", agents(&sent));
    let settings = json!({ "url": SERVER, "client_name": "Other", "client_version": "9", "user_agent": "Other/2" });
    let listing = r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"search"}]}}"#;
    let http = FakeHttp::new()
        .respond(Method::Post, "/mcp", HttpResponse::new(200, r#"{"jsonrpc":"2.0","id":1,"result":{}}"#))
        .once(Method::Post, "/mcp", 202, "")
        .once(Method::Post, "/mcp", 200, listing);
    let accounts = loaded("mcp").accounts(&http, &creds("at", settings.clone())).await.unwrap_or_default();
    assert_eq!(introduced(&http.sent()), json!({ "name": "Other", "version": "9" }));
    let kept = &accounts[0].settings;
    for name in ["client_name", "client_version", "user_agent"] {
        assert_eq!(kept[name], settings[name], "the connection keeps {name}");
    }
    let identity = loaded("mcp").identity(kept).unwrap_or_default();
    assert_eq!(identity.mcp_client(), json!({ "name": "Other", "version": "9" }));
}

#[tokio::test]
async fn a_custom_server_whose_connection_gives_nothing_sees_the_product() {
    let http = discovered();
    let chosen = entered(json!({ "url": SERVER, "label": "Tools", "client_name": "", "user_agent": " " }));
    assert!(chosen.0.begin(&http, 1).await.is_ok());
    assert_eq!(http.sent_to(Method::Post, "/register")[0].body_json()["client_name"], brand::NAME);
    assert!(agents(&http.sent()).iter().all(Option::is_none));
    let identity = loaded("mcp").identity(&json!({ "url": SERVER })).unwrap_or_default();
    assert_eq!((identity.mcp_client(), identity.user_agent()), (product(), brand::user_agent()));
}
