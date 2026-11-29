use domain::Language;
use serde_json::{Value, json};

use super::{creds, loaded, now};
use crate::descriptor::AuthSpec;
use crate::http::{FakeHttp, HttpResponse, Method};
use crate::oauth::Loopback;
use crate::provider::Provider;

const US1: &str = "https://mcp.datadoghq.com/v1/mcp";
const RESOURCE_METADATA: &str =
    r#"{"resource":"https://mcp.datadoghq.eu/v1/mcp","authorization_servers":["https://app.datadoghq.eu"]}"#;
const AUTH_METADATA: &str = r#"{"authorization_endpoint":"https://app.datadoghq.eu/oauth2/v1/authorize","token_endpoint":"https://api.datadoghq.eu/oauth2/v1/token","registration_endpoint":"https://api.datadoghq.eu/oauth2/v1/register"}"#;

fn sign_in() -> Loopback {
    let AuthSpec::Loopback(sign_in) = loaded("datadog").descriptor().auth else { panic!("not loopback") };
    sign_in
}

fn listing(http: FakeHttp) -> FakeHttp {
    let answer = HttpResponse::new(200, r#"{"jsonrpc":"2.0","id":1,"result":{}}"#).with_header("mcp-session-id", "s1");
    let tools =
        r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"search_datadog_logs"},{"name":"get_datadog_trace"}]}}"#;
    http.respond(Method::Post, "/v1/mcp", answer).once(Method::Post, "/v1/mcp", 202, "").once(
        Method::Post,
        "/v1/mcp",
        200,
        tools,
    )
}

#[test]
fn the_person_picks_the_site_and_an_unknown_one_is_refused() {
    let fields = sign_in().0.fields(Language::Portuguese);
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(names, ["site"]);
    assert_eq!(fields[0].value, "datadoghq.com");
    assert!(fields[0].setting);
    assert!(sign_in().entered(&json!({}), Language::Portuguese).is_ok());
    let refused = sign_in().entered(&json!({ "site": "ddog-gov.com" }), Language::Portuguese);
    assert!(refused.is_err_and(|told| told.contains("datadoghq.eu") && told.starts_with("Use um dos sites")));
    let provider = loaded("datadog");
    let capabilities = provider.descriptor().capabilities.clone();
    assert_eq!(capabilities, ["mcp", "observability"].map(domain::connection::Capability::from));
    let main = provider.offered(None).unwrap_or_default();
    assert_eq!(main.capabilities, [domain::connection::Capability::from("mcp")]);
    assert_eq!(main.actions, ["mcp.tools"]);
    let keys = provider.offered(Some("access_token")).unwrap_or_default();
    assert_eq!(keys.capabilities, [domain::connection::Capability::from("observability")]);
    assert_eq!(keys.actions.len(), 15);
    assert!(keys.actions.iter().all(|action| action.starts_with("observability.")));
    assert!(!provider.presentation(Language::Portuguese).hidden);
    assert_eq!(provider.presentation(Language::English).button, "Continue on Datadog");
}

#[tokio::test]
async fn signing_in_uses_the_mcp_server_of_the_site_and_the_grant_refreshes_against_it() {
    let http = FakeHttp::new()
        .once(Method::Get, "/.well-known/oauth-protected-resource/v1/mcp", 200, RESOURCE_METADATA)
        .once(Method::Get, "/.well-known/oauth-authorization-server", 200, AUTH_METADATA)
        .once(Method::Post, "/register", 201, r#"{"client_id":"dyn1"}"#)
        .once(Method::Post, "/token", 200, r#"{"access_token":"at","refresh_token":"rt","expires_in":3600}"#)
        .once(Method::Post, "/token", 200, r#"{"access_token":"at2","expires_in":3600}"#);
    let Ok(chosen) = sign_in().entered(&json!({ "site": "app.datadoghq.eu" }), Language::Portuguese) else {
        panic!("refused")
    };
    assert_eq!(chosen.0.name(), "datadog");
    let started = chosen.0.begin(&http, 4321).await;
    let Ok(started) = started else { panic!("{started:?}") };
    assert!(started.url.starts_with("https://app.datadoghq.eu/oauth2/v1/authorize?"), "{}", started.url);
    assert!(started.url.contains("resource=https%3A%2F%2Fmcp.datadoghq.eu%2Fv1%2Fmcp"), "{}", started.url);
    let grant = chosen.finish(&http, &started, &started.state, "c1", now()).await;
    let Ok(grant) = grant else { panic!("{grant:?}") };
    assert_eq!(grant.extra["resource"], "https://mcp.datadoghq.eu/v1/mcp");
    assert_eq!(grant.refresh_token.as_deref(), Some("rt"));
    let fresh = sign_in().0.refresh(&http, &grant, now()).await;
    assert_eq!(fresh.map(|grant| grant.access_token), Ok("at2".to_owned()));
}

#[tokio::test]
async fn the_account_points_runs_at_the_site_mcp_server_and_lists_its_tools() {
    let provider = loaded("datadog");
    let http = listing(FakeHttp::new());
    let accounts = provider.accounts(&http, &creds("at", json!({}))).await;
    let Ok([account]) = accounts.as_deref() else { panic!("{accounts:?}") };
    assert_eq!(account.label, "Datadog");
    assert_eq!(
        account.settings,
        json!({ "url": US1, "site": "datadoghq.com", "shown": { "tools": 2, "host": "datadoghq.com" } })
    );
    assert_eq!(http.sent()[0].url, US1);
    assert_eq!(http.sent()[0].header_value("authorization"), Some("Bearer at"));
    let tools =
        r#"{"jsonrpc":"2.0","id":3,"result":{"tools":[{"name":"search_datadog_logs"},{"name":"get_datadog_trace"}]}}"#;
    let http = FakeHttp::new().once(Method::Post, "/v1/mcp", 200, tools);
    let stored = creds("at", account.settings.clone());
    let listed = provider.call(&http, &stored, "mcp.tools", &json!({}), "k").await;
    assert_eq!(listed, Ok(json!([{ "name": "search_datadog_logs" }, { "name": "get_datadog_trace" }])));
    assert_eq!(http.sent().len(), 1);
    assert_eq!(http.sent()[0].header_value("mcp-session-id"), Some("s1"));
}

const KEYS: &str = r#"{"api_key":"ak","application_key":"pk"}"#;

#[tokio::test]
async fn a_service_account_enters_its_keys_and_is_checked_against_the_site_rest_api() {
    let provider = loaded("datadog");
    let [alternate] = provider.alternatives(Language::Portuguese).try_into().unwrap_or_else(|_| panic!("one"));
    assert_eq!(alternate.key, "access_token");
    let AuthSpec::Token(spec) = alternate.auth else { panic!("not a token") };
    let names: Vec<&str> = spec.fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(names, ["site", "api_key", "application_key"]);
    assert!(spec.fields[2].help.contains("Service Accounts") && spec.fields[2].help.contains("logs_read_data"));
    let given = json!({ "site": "app.datadoghq.eu", "api_key": " ak ", "application_key": "pk" });
    let Ok(token) = spec.access_token(&given, Language::Portuguese) else { panic!("refused") };
    let keys: Value = serde_json::from_str(&token).unwrap_or_default();
    assert_eq!(keys, json!({ "api_key": "ak", "application_key": "pk" }));
    let http = FakeHttp::new().once(Method::Get, "/api/v1/validate", 200, r#"{"valid":true}"#).once(
        Method::Get,
        "/api/v1/dashboard",
        200,
        r#"{"dashboards":[]}"#,
    );
    let accounts = provider.accounts(&http, &creds(&token, spec.settings(&given))).await;
    let Ok([account]) = accounts.as_deref() else { panic!("{accounts:?}") };
    assert_eq!(account.label, "Datadog EU1");
    assert!(account.settings.get("url").is_none(), "{}", account.settings);
    let sent = &http.sent()[0];
    assert_eq!(sent.url, "https://api.datadoghq.eu/api/v1/validate");
    assert_eq!((sent.header_value("dd-api-key"), sent.header_value("dd-application-key")), (Some("ak"), Some("pk")));
    assert_eq!(http.sent()[1].url, "https://api.datadoghq.eu/api/v1/dashboard?count=1");
    assert_eq!(http.sent()[1].header_value("dd-application-key"), Some("pk"));
    let wrong = provider.accounts(&FakeHttp::new(), &creds(KEYS, json!({ "site": "ddog-gov.com" }))).await;
    assert!(wrong.is_err());
}

#[tokio::test]
async fn a_wrong_key_is_refused_at_connect_naming_which_one() {
    let provider = loaded("datadog");
    let stored = creds(KEYS, json!({ "site": "datadoghq.com" }));
    let api = FakeHttp::new().once(Method::Get, "/api/v1/validate", 403, r#"{"errors":["Forbidden"]}"#);
    let refused = provider.accounts(&api, &stored).await.err().unwrap_or_else(|| panic!("accepted"));
    assert_eq!(refused.class, crate::error::ErrorClass::Auth);
    assert!(refused.message.contains("refused the API key"), "{}", refused.message);
    assert_eq!(api.sent().len(), 1);
    let application = FakeHttp::new().once(Method::Get, "/api/v1/validate", 200, r#"{"valid":true}"#).once(
        Method::Get,
        "/api/v1/dashboard",
        401,
        r#"{"errors":["Unauthorized"]}"#,
    );
    let refused = provider.accounts(&application, &stored).await.err().unwrap_or_else(|| panic!("accepted"));
    assert_eq!(refused.class, crate::error::ErrorClass::Auth);
    assert!(refused.message.contains("refused the application key"), "{}", refused.message);
    let told = provider.messages(Language::Portuguese);
    assert!(
        told.get(&refused.message)
            .is_some_and(|text| text.starts_with("O Datadog aceitou a API key mas recusou a application key"))
    );
    let spanish = provider.messages(Language::Spanish);
    assert!(spanish.get(&refused.message).is_some_and(|text| text.contains("rechazó la application key")));
    let down = FakeHttp::new().once(Method::Get, "/api/v1/validate", 200, r#"{"valid":true}"#).once(
        Method::Get,
        "/api/v1/dashboard",
        503,
        "",
    );
    let failed = provider.accounts(&down, &stored).await.err().unwrap_or_else(|| panic!("accepted"));
    assert_eq!(failed.class, crate::error::ErrorClass::Transient);
}

#[tokio::test]
async fn a_service_account_searches_logs_over_rest() {
    let provider = loaded("datadog");
    let found =
        r#"{"data":[{"id":"l1","attributes":{"message":"boom","service":"web"}}],"meta":{"page":{"after":"c2"}}}"#;
    let http = FakeHttp::new().once(Method::Post, "/api/v2/logs/events/search", 200, found);
    let args = json!({ "query": "service:web", "from": "now-1h", "limit": 5, "indexes": ["main"] });
    let stored = creds(KEYS, json!({ "site": "datadoghq.com" }));
    let answer = provider.call(&http, &stored, "observability.search", &args, "k").await;
    assert_eq!(answer, Ok(json!({ "items": [{ "id": "l1", "message": "boom", "service": "web" }], "next": "c2" })));
    let sent = &http.sent()[0];
    assert_eq!(sent.url, "https://api.datadoghq.com/api/v2/logs/events/search");
    assert_eq!(
        sent.body_json(),
        json!({ "filter": { "query": "service:web", "from": "now-1h", "to": "now", "indexes": ["main"] }, "page": { "limit": 5 }, "sort": "-timestamp" })
    );
    let spans = FakeHttp::new().once(Method::Post, "/api/v2/spans/events/search", 200, r#"{"data":[]}"#);
    let traced = provider.call(&spans, &stored, "observability.trace", &json!({ "trace": "abc" }), "k").await;
    assert_eq!(traced, Ok(json!({ "trace": "abc", "spans": [], "next": "" })));
    let body = spans.sent()[0].body_json();
    assert_eq!(body["data"]["type"], "search_request");
    assert_eq!(body["data"]["attributes"]["filter"]["query"], "trace_id:abc");
}

#[tokio::test]
async fn a_metric_is_queried_in_epoch_seconds_from_relative_moments() {
    let provider = loaded("datadog");
    let series = r#"{"series":[{"metric":"m","scope":"*","expression":"avg:m{*}","pointlist":[[1,2]]}]}"#;
    let http = FakeHttp::new().once(Method::Get, "/api/v1/query", 200, series);
    let stored = creds(KEYS, json!({}));
    let args = json!({ "query": "avg:m{*}", "from": "1700000000", "to": "1700003600000" });
    let answer = provider.call(&http, &stored, "observability.metric", &args, "k").await;
    let Ok(answer) = answer else { panic!("{answer:?}") };
    assert_eq!(answer["series"][0]["points"], json!([[1, 2]]));
    assert_eq!(
        http.sent()[0].url,
        "https://api.datadoghq.com/api/v1/query?from=1700000000&to=1700003600&query=avg%3Am%7B*%7D"
    );
}
