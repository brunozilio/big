use serde_json::Value;

use super::fixture;
use crate::{Config, Provider};

const HOSTED: &str = r#"
export function provider() { return { id: "hosted", name: "Hosted", access: "code" }; }
export function base(_, ctx) {
  const started = ctx.process.start({ key: "server", command: "/bin/sh", args: ["-c", "echo {port} > port; sleep 30"], port: true });
  return `http://127.0.0.1:${started.port}`;
}
export const retriesAfterRefresh = (_, ctx) => ctx.process.status({ key: "server" }) === "running";
export function catalog(_, ctx) { return { answered: { listed: ctx.install.list() } }; }
export function page({ value }, ctx) {
  const models = value.listed.map((item) => ctx.catalog.option({ id: item.name, label: `${item.state} ${item.files.map((file) => file.path).join(",")}` }));
  return { models, next: null };
}
export function fields(_, ctx) {
  try { ctx.install.run({ name: "tool", program: "tool", steps: [] }); return [{ name: "installed" }]; }
  catch (error) { return [{ name: String(error.message ?? error) }]; }
}
export function signIn(_, ctx) {
  const ran = ctx.install.run({ name: "tool", program: "tool", steps: [{ run: { command: "/bin/sh", args: ["-c", "echo hi > tool"] } }] });
  return { auth: { access_token: ran.state, refresh_token: "", account_id: "", expires_at: null } };
}
"#;

#[cfg(unix)]
#[test]
fn a_provider_starts_its_own_server_in_its_data_folder_lists_what_it_installed_and_installs_only_while_signing_in() {
    let data = tempfile::tempdir().expect("data");
    crate::scripted::keep_data(data.path().to_path_buf());
    let hosted = fixture("hosted", &[("index.ts", HOSTED)]);
    let config = Config::default();
    let base = hosted.base(&config);
    let port = base.rsplit(':').next().unwrap_or_default().to_owned();
    assert!(port.parse::<u16>().is_ok(), "{base}");
    let written = data.path().join("hosted/port");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::fs::read_to_string(&written).map(|said| said.trim().to_owned()).ok().as_deref() != Some(port.as_str()) {
        assert!(std::time::Instant::now() < deadline, "the server never wrote its port in the data folder");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(hosted.base(&config), base, "a running server is reused");
    assert!(hosted.retries_after_refresh(0));
    crate::scripted::stop_processes();
    assert!(!hosted.retries_after_refresh(0), "stopping the providers' processes stops it");

    let refused = hosted.fields(domain::Language::English);
    assert!(refused[0]["name"].as_str().is_some_and(|said| said.contains("not approved")), "{refused}");
    let host = crate::testing::ScriptedHost::new([], []);
    let signed = hosted.sign_in(&host).expect("signed in");
    assert_eq!(signed.auth.map(|auth| auth.access_token), Some("installed".to_owned()));

    let call = hosted.catalog(&config, "");
    let listed = call.answered.expect("the catalog answers without a request");
    let page = hosted.page(&config, &listed).expect("page");
    let shown: Vec<(String, String)> =
        page.models.iter().map(|model| (model.id.clone(), model.label.clone())).collect();
    assert_eq!(shown, vec![("hosted:tool".to_owned(), "installed tool".to_owned())]);
    assert_eq!(listed["listed"][0]["files"][0]["bytes"], Value::from(3));
}
