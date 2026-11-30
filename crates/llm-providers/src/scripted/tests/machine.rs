use serde_json::Value;

use super::fixture;
use crate::{Config, Provider};

const HOSTED: &str = r#"
export function provider() { return { id: "hosted", name: "Hosted", access: "code" }; }
export function base(_, ctx) {
  const started = ctx.process.start({ key: "server", command: "/bin/sh", args: ["-c", "echo {port} > port; sleep 30"], port: true });
  return `http://127.0.0.1:${started.port}`;
}
export const retriesAfterRefresh = (_, ctx) => ctx.process.status({ key: "server" }) === "running" && typeof ctx.process.which({ command: "sh" }) === "string";
export function catalog(_, ctx) { return { answered: { listed: ctx.install.list() } }; }
export function page({ value }, ctx) {
  const models = value.listed.map((item) => ctx.catalog.option({ id: item.name, label: `${item.state} ${item.files.map((file) => file.path).join(",")}` }));
  return { models, next: null };
}
export function fields(_, ctx) {
  try { ctx.install.run({ name: "tool", program: "tool", steps: [] }); return [{ name: "installed" }]; }
  catch (error) { return [{ name: String(error.message ?? error) }]; }
}
export function locals({ language }, ctx) {
  return ctx.install.list().map((item) => ({ key: item.name, name: `${item.name} ${language}`, state: item.state, run: null, extra: 1 }));
}
export function resumeLocal({ key, config }, ctx) {
  const asked = ctx.http.get({ url: "https://hub.test/files", headers: [["authorization", `Bearer ${config.auth.access_token}`]] });
  const steps = [{ run: { command: "/bin/sh", args: ["-c", `echo ${asked.status} > more`] } }];
  ctx.install.run({ name: key, program: "more", steps });
}
export function warm({ model, config }, ctx) {
  const reached = ctx.http.post({ url: `http://127.0.0.1:1/${model}`, headers: [], body: config.auth.access_token });
  if (reached.status !== 200) throw new Error(`answered ${reached.status}`);
}
export function removeLocal({ key }, ctx) { ctx.install.remove({ name: key }); }
export function signIn(_, ctx) {
  const ran = ctx.install.run({ name: "tool", program: "tool", steps: [{ run: { command: "/bin/sh", args: ["-c", "echo hi > tool"] } }] });
  return { auth: { access_token: ran.state, refresh_token: "", account_id: "", expires_at: null } };
}
"#;

#[cfg(unix)]
fn a_slow_answer_keeps_the_server(hosted: &crate::scripted::ScriptedProvider, config: &Config, port: &str) {
    use std::io::{Read, Write};
    let later = || std::time::Instant::now() + std::time::Duration::from_secs(3600);
    let listener = std::net::TcpListener::bind(format!("127.0.0.1:{port}")).expect("the fake server's port");
    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let serving = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("asked");
        let _ = socket.read(&mut [0; 4096]);
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nab").expect("half");
        finished.recv().expect("told to finish");
        socket.write_all(b"cd").expect("rest");
    });
    let cancel = crate::model::CancellationToken::new();
    let url = format!("{}/v1", hosted.base(config));
    let running = || hosted.retries_after_refresh(0);
    let text = platform::runtime::block_on(async {
        let http: &dyn crate::model::http::Http = &crate::model::http::NetHttp;
        let response = http.post_streaming(&url, &[], "{}", &cancel).await.expect("opened");
        crate::scripted::sweep_processes(later());
        assert!(running(), "an answer still arriving keeps the server past its idle time");
        finish.send(()).expect("finishing");
        response.text(&cancel).await.expect("read")
    });
    assert_eq!(text.expect("runtime"), "abcd");
    serving.join().expect("served");
    assert!(running());
    crate::scripted::sweep_processes(later());
    assert!(!running(), "once the answer ends the idle time counts again");
}

#[cfg(unix)]
fn a_model_kept_here_is_listed_continued_and_removed(hosted: &crate::scripted::ScriptedProvider, config: Config) {
    let names = || -> Vec<(String, String)> {
        hosted.locals(domain::Language::English).into_iter().map(|local| (local.name, local.state)).collect()
    };
    let tool = ("tool en".to_owned(), "installed".to_owned());
    assert_eq!(names(), vec![tool.clone()]);
    let host = crate::testing::ScriptedHost::new([(200, "{}".to_owned())], []);
    hosted.resume_local("more", &config, &host).expect("continued with the signed-in account, without a new sign-in");
    assert_eq!(names(), vec![("more en".to_owned(), "installed".to_owned()), tool.clone()]);
    let host = crate::testing::ScriptedHost::new([(200, "{}".to_owned()), (503, String::new())], []);
    hosted.warm("m", &config, &host).expect("loaded ahead");
    assert!(hosted.warm("m", &config, &host).expect_err("refused").to_string().contains("503"));
    hosted.remove_local("more").expect("removed");
    assert_eq!(names(), vec![tool]);
    let bare = fixture("bare", &[("index.ts", "export function provider() { return { id: 'bare', name: 'Bare', access: 'code' }; }")]);
    assert!(hosted.keeps_locals() && !bare.keeps_locals());
    assert!(hosted.warms() && !bare.warms());
    assert!(bare.locals(domain::Language::English).is_empty());
    assert!(bare.resume_local("x", &config, &host).is_err() && bare.remove_local("x").is_err());
}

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
    a_slow_answer_keeps_the_server(&hosted, &config, &port);
    assert!(!hosted.base(&config).is_empty(), "it starts again once it was stopped for idleness");
    assert!(hosted.retries_after_refresh(0));
    crate::scripted::stop_processes();
    assert!(!hosted.retries_after_refresh(0), "stopping the providers' processes stops it");

    let refused = hosted.fields(domain::Language::English);
    assert!(refused[0]["name"].as_str().is_some_and(|said| said.contains("not approved")), "{refused}");
    let host = crate::testing::ScriptedHost::new([], []);
    let signed = hosted.sign_in(&host).expect("signed in");
    let signed_config = signed.clone();
    assert_eq!(signed.auth.map(|auth| auth.access_token), Some("installed".to_owned()));

    let call = hosted.catalog(&config, "");
    let listed = call.answered.expect("the catalog answers without a request");
    let page = hosted.page(&config, &listed).expect("page");
    let shown: Vec<(String, String)> =
        page.models.iter().map(|model| (model.id.clone(), model.label.clone())).collect();
    assert_eq!(shown, vec![("hosted:tool".to_owned(), "installed tool".to_owned())]);

    a_model_kept_here_is_listed_continued_and_removed(&hosted, signed_config);
    assert_eq!(listed["listed"][0]["files"][0]["bytes"], Value::from(3));
}

const ASKING: &str = r#"
export function provider() { return { id: "asking", name: "Asking", access: "code" }; }
export function fields({ language }, ctx) {
  const tried = (name) => {
    try { ctx.call(`process.${name}`, {}); return "answered"; }
    catch (error) { return String(error.message ?? error); }
  };
  const names = [...NAMES, "teleport"];
  return names.map((name) => ({ name, said: tried(name) }));
}
"#;

#[test]
fn the_sdk_types_name_the_process_calls_a_provider_has() {
    let file = "sdk/machine.ts";
    let text = content::builtin_text(file).expect("the types are built in");
    let surface = script::exported(file, &text, "surface").expect("surface");
    let mut typed: Vec<String> =
        surface["providerProcess"].as_object().expect("calls").keys().cloned().collect();
    typed.sort();
    let mut real = crate::scripted::machine::PROCESS_CALLS.map(str::to_owned).to_vec();
    real.sort();
    assert_eq!(typed, real);
    let source = ASKING.replace("NAMES", &serde_json::to_string(&typed).expect("names"));
    let asking = fixture("asking", &[("index.ts", &source)]);
    let said = asking.fields(domain::Language::English);
    for field in said.as_array().expect("fields") {
        let refused = field["said"].as_str().is_some_and(|said| said.contains("is not a function"));
        assert_eq!(refused, field["name"] == "teleport", "{field}");
    }
}

#[derive(Default)]
struct Lending(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl crate::scripted::Lender for Lending {
    fn call(&self, provider: &str, name: &str, arguments: &Value) -> Option<Result<Value, String>> {
        let mut asked = self.0.lock().expect("asked");
        asked.push(format!("{provider} {name} {}", arguments["key"].as_str().unwrap_or_default()));
        (name != "status").then(|| Ok(serde_json::json!({ "state": "running", "started": false, "port": 7 })))
    }

    fn hold(&self, port: u16) -> Option<crate::scripted::Hold> {
        (port == 7).then(|| Box::new(()) as crate::scripted::Hold)
    }
}

#[cfg(unix)]
#[test]
fn a_process_is_borrowed_when_someone_lends_it_and_started_here_when_nobody_answers() {
    let data = tempfile::tempdir().expect("data");
    crate::scripted::keep_data(data.path().to_path_buf());
    let lending = Lending::default();
    let asked = std::sync::Arc::clone(&lending.0);
    crate::scripted::borrow_from(Box::new(lending));
    let hosted = fixture("hosted", &[("index.ts", HOSTED)]);
    assert_eq!(hosted.base(&Config::default()), "http://127.0.0.1:7");
    assert!(!data.path().join("hosted/port").exists(), "nothing was started here");
    assert!(!hosted.retries_after_refresh(0), "an unanswered call looks here, where nothing runs");
    assert_eq!(*asked.lock().expect("asked"), ["hosted start server", "hosted status server"]);
    assert!(crate::scripted::held("http://127.0.0.1:7/v1").is_some());
    assert!(crate::scripted::held("http://127.0.0.1:9/v1").is_none());
    let here = crate::scripted::lent("hosted", "status", &serde_json::json!({ "key": "server" }));
    assert_eq!(here, Ok(serde_json::json!("absent")), "who lends answers from its own processes");
}
