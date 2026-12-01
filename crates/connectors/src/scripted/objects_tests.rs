use objects::{Asked, Failure, Operation, Span};

use crate::http::{FakeHttp, Method};
use crate::provider::Provider;
use crate::scripted::ScriptedProvider;

const CONNECTOR: &str = r#"
export const provider = () => ({ schema_version: 2, name: "Shelf", capabilities: [], auth: { kind: "token", fields: [] }, actions: [] });
export const objectsEnvironment = () => ["PATH"];
export function objects(asked, ctx) {
  if (asked.place === "broken") throw Object.assign(new Error("no key"), { class: { kind: "auth" } });
  const token = ctx.http({ method: "GET", url: "https://keys.test/token" }).body;
  const range = asked.range ? { range: `bytes=${asked.range.start}-${asked.range.end}` } : {};
  const seen = Object.keys(asked.environment).join(",");
  const headers = { authorization: token, "x-sha": asked.sha256, "x-environment": seen, ...range };
  return { method: "GET", url: `https://${asked.place}.test/${asked.key}`, headers, sha256Header: "x-kept" };
}
export const objectsListed = ({ body }) => ({ objects: body.split(" ").map((key) => ({ key, size: 1 })), cursor: null });
export const objectsFailed = ({ status }) => (status === 418 ? { kind: "exists" } : { kind: "unknown" });
"#;

fn connector(source: &str) -> ScriptedProvider {
    let folder = tempfile::tempdir().expect("folder");
    let place = folder.path().join("connectors/shelf");
    std::fs::create_dir_all(&place).expect("dir");
    std::fs::write(place.join("index.ts"), source).expect("write");
    ScriptedProvider::load_in(Some(folder.path()), "connectors/shelf/index.ts").expect("connector")
}

#[tokio::test]
async fn a_connector_only_describes_the_request_with_the_environment_it_declared() {
    let provider = connector(CONNECTOR);
    let source = provider.objects().expect("it keeps objects");
    let http = FakeHttp::new().always(Method::Get, "keys.test", 200, "signed");
    let mut asked = Asked::new(Operation::Get, "bucket", "a/b".into());
    asked.sha256 = "ff".into();
    asked.range = Some(Span { start: 1, end: 5_000_000_000 });
    let request = source.request(&http, &asked).await.expect("described");
    assert_eq!((request.method.as_str(), request.url.as_str()), ("GET", "https://bucket.test/a/b"));
    let header = |name: &str| request.headers.get(name).cloned().unwrap_or_default();
    assert_eq!((header("authorization"), header("x-sha"), header("x-environment")), ("signed".into(), "ff".into(), "PATH".into()));
    assert_eq!(header("range"), "bytes=1-5000000000");
    assert_eq!(request.sha256_header.as_deref(), Some("x-kept"));
    let refused = source.request(&http, &Asked::new(Operation::Get, "broken", "a/b".into())).await;
    assert_eq!(refused.err().map(|error| error.class), Some(crate::ErrorClass::Auth));

    let page = source.listed(&asked, "a/b c/d").expect("listed");
    assert_eq!(page.objects.iter().map(|found| found.key.as_str()).collect::<Vec<_>>(), ["a/b", "c/d"]);
    assert_eq!(source.failed(&asked, 418, ""), Failure::Exists);
    assert_eq!(source.failed(&asked, 404, ""), Failure::Missing, "a kind it does not know falls back to the status");
}

#[test]
fn a_connector_without_the_export_keeps_no_objects() {
    let plain = CONNECTOR.replace("export function objects(", "function objects(");
    assert!(connector(&plain).objects().is_none());
}

#[tokio::test]
async fn what_the_connector_remembers_for_the_storage_stays_in_the_process_and_is_there_before_any_database() {
    let remembering = CONNECTOR.replace(
        r#"const token = ctx.http({ method: "GET", url: "https://keys.test/token" }).body;"#,
        r#"let token = asked.renewed ? null : ctx.memory.get({ name: "token" });
  if (token === null) { token = ctx.http({ method: "GET", url: "https://keys.test/token" }).body; ctx.memory.set({ name: "token", value: token }); }"#,
    );
    let provider = connector(&remembering);
    let source = provider.objects().expect("it keeps objects");
    let http = FakeHttp::new().always(Method::Get, "keys.test", 200, "signed");
    let mut asked = Asked::new(Operation::Get, "bucket", "a/b".into());
    for _ in 0..3 {
        let request = source.request(&http, &asked).await.expect("described");
        assert_eq!(request.headers["authorization"], "signed");
    }
    assert_eq!(http.sent_to(Method::Get, "keys.test").len(), 1);
    asked.renewed = true;
    source.request(&http, &asked).await.expect("described");
    assert_eq!(http.sent_to(Method::Get, "keys.test").len(), 2, "a refused access is renewed");
    assert!(crate::memory::installed().is_none(), "nothing went to the database");
}
