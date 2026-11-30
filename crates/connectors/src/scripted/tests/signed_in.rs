use serde_json::{Value, json};

use super::{creds, installed, now};
use crate::descriptor::AuthSpec;
use crate::error::ErrorClass;
use crate::http::{FakeHttp, Method};
use crate::oauth::{Loopback, Proceeded};
use crate::provider::Provider;

const CODE: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
import { fetchJson } from "sdk/connectors/index.ts";
const AUTHORIZE = "https://login.notes.test/authorize";
const TOKEN = "https://login.notes.test/token";
export function provider() {
  return { schema_version: 2, name: "Coded", capabilities: ["notes"], auth: { kind: "loopback" },
    actions: [read("notes.list", object([]), object([]), looks())] };
}
export const signIn = {
  name: () => AUTHORIZE,
  fields: () => [],
  begin: ({ port }, ctx) => ctx.oauth.code.begin({ authorize_url: AUTHORIZE, token_url: TOKEN, client_id: "cid", scopes: ["notes", "offline_access"], port }),
  exchange: ({ authorization, code, now }, ctx) => ctx.oauth.code.exchange({ token_url: TOKEN, client_id: "cid", authorization, code, now }),
  refresh: ({ grant, now }, ctx) => ctx.oauth.code.refresh({ token_url: TOKEN, client_id: "cid", grant, now }),
};
export function call({ args, creds }, ctx) {
  return fetchJson(ctx, { method: "GET", url: `https://notes.test/me/notes?top=${args.limit}`, headers: { authorization: `Bearer ${creds.token}` } });
}
"#;

const DISCOVERED: &str = r#"import { looks, object, read } from "sdk/connectors/contracts.ts";
import { ActionError, send } from "sdk/connectors/index.ts";
const REDIRECT = "http://127.0.0.1:18093";
const token = (ctx) => ctx.crypto.random({ bytes: 32, output: "base64url" });
const posted = (ctx, url, body) => JSON.parse(send(ctx, { method: "POST", url, headers: { "user-agent": "notes/1" }, body: JSON.stringify(body) }).body);
const granted = (client, found, previous, now) => ({
  access_token: JSON.stringify({ token: found.accessToken, account: client.account }),
  refresh_token: found.refreshToken ?? previous,
  expires_at: new Date((now + 3600) * 1000).toISOString(),
  scope: null, client: null, extra: client,
});
export function provider() {
  return { schema_version: 2, name: "Discovered", capabilities: ["notes"], auth: { kind: "loopback" },
    actions: [read("notes.list", object([]), object([]), looks())] };
}
export const signIn = {
  name: () => "discovered",
  port: () => 18093,
  begin(_, ctx) {
    const nonce = token(ctx);
    return { url: `https://notes.test/start?nonce=${nonce}`, state: nonce, verifier: "", redirect_uri: REDIRECT, carried: null };
  },
  proceed({ authorization, query }, ctx) {
    if (query.nonce !== authorization.state) throw new ActionError("auth", "the answer does not belong to this sign-in");
    const client = { ...posted(ctx, "https://id.notes.test/register", { issuer: query.issuer, redirects: [REDIRECT] }), account: query.account };
    const verifier = token(ctx);
    const challenge = ctx.crypto.sha256({ data: verifier, output: "base64url" });
    const url = `https://id.notes.test/authorize?client_id=${client.id}&code_challenge=${challenge}`;
    return { authorization: { url, state: token(ctx), verifier, redirect_uri: REDIRECT, carried: client } };
  },
  exchange({ authorization, code, now }, ctx) {
    const found = posted(ctx, "https://id.notes.test/token", { code, verifier: authorization.verifier });
    return granted(authorization.carried, found, null, now);
  },
  refresh({ grant, now }, ctx) {
    const found = posted(ctx, "https://id.notes.test/token", { refresh: grant.refresh_token });
    return granted(grant.extra, found, grant.refresh_token, now);
  },
};
export function call() { return null; }
"#;

fn sign_in(name: &str, source: &str) -> (tempfile::TempDir, Loopback) {
    let (folder, provider) = installed(name, source);
    let provider = provider.unwrap_or_else(|error| panic!("{error}"));
    let AuthSpec::Loopback(sign_in) = provider.descriptor().auth else { panic!("not loopback") };
    (folder, sign_in)
}

fn body(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_default()
}

#[tokio::test]
async fn the_host_s_code_sign_in_authorizes_with_pkce_and_exchanges_the_code_for_a_grant() {
    let answer = r#"{"access_token":"at","refresh_token":"rt","expires_in":3600}"#;
    let http = FakeHttp::new().once(Method::Post, "/token", 200, answer);
    let (_folder, sign_in) = sign_in("coded", CODE);
    let started = sign_in.0.begin(&http, 4321).await.unwrap_or_else(|error| panic!("{error:?}"));
    assert!(started.url.starts_with("https://login.notes.test/authorize?"), "{}", started.url);
    let url = url::Url::parse(&started.url).unwrap_or_else(|_| panic!("bad url: {}", started.url));
    let query: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let get = |key: &str| query.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    assert_eq!(get("response_type").as_deref(), Some("code"));
    assert_eq!(get("code_challenge_method").as_deref(), Some("S256"));
    assert_eq!(get("redirect_uri").as_deref(), Some("http://127.0.0.1:4321/api/connections/oauth/callback"));
    assert!(get("scope").unwrap_or_default().contains("offline_access"), "{}", started.url);
    let grant = sign_in.finish(&http, &started, &started.state, "c1", now()).await;
    let Ok(grant) = grant else { panic!("{grant:?}") };
    assert_eq!(grant.refresh_token.as_deref(), Some("rt"));
    assert!(http.sent_to(Method::Post, "/token")[0].body_text().contains("grant_type=authorization_code"));
}

#[tokio::test]
async fn an_action_sends_the_token_of_the_connection_to_the_service() {
    let (_folder, provider) = installed("coded", CODE);
    let provider = provider.unwrap_or_else(|error| panic!("{error}"));
    let http = FakeHttp::new().always(Method::Get, "/me/notes", 200, r#"[{"id":"n1"}]"#);
    let listed = provider.call(&http, &creds("at", json!({})), "notes.list", &json!({ "limit": 5 }), "k").await;
    assert_eq!(listed, Ok(json!([{ "id": "n1" }])));
    assert_eq!(http.sent()[0].url, "https://notes.test/me/notes?top=5");
    assert_eq!(http.sent()[0].header_value("authorization"), Some("Bearer at"));
}

#[tokio::test]
async fn a_sign_in_that_discovers_the_account_goes_on_to_a_second_authorization_and_renews_it() {
    let http = FakeHttp::new()
        .once(Method::Post, "/register", 200, r#"{"id":"cid"}"#)
        .once(Method::Post, "/token", 200, r#"{"accessToken":"at","refreshToken":"rt"}"#);
    let (_folder, sign_in) = sign_in("discovered", DISCOVERED);
    assert_eq!(sign_in.0.callback_port(), Some(18093));
    let begun = sign_in.0.begin(&http, 7420).await.unwrap_or_else(|error| panic!("{error:?}"));
    let query = json!({ "nonce": begun.state, "issuer": "https://id.notes.test", "account": "81" });
    let Ok(Proceeded::Redirect(next)) = sign_in.proceed(&http, &begun, &query, now()).await else {
        panic!("the sign-in goes on")
    };
    assert_eq!(http.sent()[0].header_value("user-agent"), Some("notes/1"));
    assert_eq!(body(&http.sent()[0].body_text())["redirects"], json!(["http://127.0.0.1:18093"]));
    assert!(next.url.contains("client_id=cid") && next.redirect_uri == "http://127.0.0.1:18093", "{}", next.url);
    let grant = sign_in.0.exchange(&http, &next, "code1", now()).await.unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!(body(&http.sent()[1].body_text()), json!({ "code": "code1", "verifier": next.verifier }));
    assert_eq!(body(&grant.access_token), json!({ "token": "at", "account": "81" }));
    let renewing = FakeHttp::new().once(Method::Post, "/token", 200, r#"{"accessToken":"at2"}"#);
    let renewed = sign_in.0.refresh(&renewing, &grant, now()).await.unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!(body(&renewed.access_token)["token"], "at2");
    assert_eq!(renewed.refresh_token.as_deref(), Some("rt"), "the answer gave none, so the old one is kept");
}

#[tokio::test]
async fn an_answer_for_another_sign_in_is_refused_before_anything_is_sent() {
    let http = FakeHttp::new();
    let (_folder, sign_in) = sign_in("discovered", DISCOVERED);
    let begun = sign_in.0.begin(&http, 1).await.unwrap_or_else(|error| panic!("{error:?}"));
    let refused = sign_in.proceed(&http, &begun, &json!({ "nonce": "other" }), now()).await;
    assert!(matches!(refused, Err(ref error) if error.class == ErrorClass::Auth), "{refused:?}");
    assert!(http.sent().is_empty());
}
