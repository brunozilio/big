use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::Arc;
use std::time::Instant;

use super::super::{Fence, Owner};
use super::*;
use crate::plugins::Session;
use crate::tools::Workspace;

fn workspace() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().expect("dir");
    let mut workspace = Workspace::new(dir.path());
    workspace.services.plugins = Some(Arc::new(Session::default()));
    (dir, workspace)
}

fn call(workspace: &Workspace, owner: Owner<'_>, function: &str, arguments: &Value) -> Result<Value, String> {
    let streams = Streams::default();
    let fence = Fence::of(&[]).owned_by(owner);
    super::super::call(&Reach { workspace, fence, streams: Some(&streams), deadline: None }, function, arguments)
}

fn started(workspace: &Workspace, owner: Owner<'_>) -> u16 {
    let launch = json!({ "key": "served", "command": "sleep", "args": ["60"], "cwd": ".", "port": true });
    let started = call(workspace, owner, "process.start", &launch).expect("started");
    started["port"].as_u64().and_then(|port| u16::try_from(port).ok()).expect("a port")
}

fn serving(port: u16, answers: Vec<String>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("bind");
    let port = listener.local_addr().expect("address").port();
    let served = std::thread::spawn(move || {
        answers
            .into_iter()
            .map(|answer| {
                let (mut socket, _) = listener.accept().expect("asked");
                let mut asked = [0; 4096];
                let read = socket.read(&mut asked).expect("read");
                socket.write_all(answer.as_bytes()).expect("answer");
                String::from_utf8_lossy(&asked[..read]).lines().next().unwrap_or_default().to_owned()
            })
            .collect()
    });
    (port, served)
}

fn page(body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len())
}

fn redirect(to: &str) -> String {
    format!("HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n")
}

const ME: Owner<'static> = Owner::Plugin("me");

#[test]
fn a_plugin_reaches_the_plain_server_it_started_by_its_port_on_this_machine() {
    let (_dir, workspace) = workspace();
    let port = started(&workspace, ME);
    let stream = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/event-stream\r\n\r\ndata: one\n\n".to_owned();
    let (_, served) = serving(port, vec![page("hi"), redirect("/b"), page("there"), page("{}"), stream]);
    let url = |host: &str| json!({ "url": format!("http://{host}:{port}/a") });
    let fetched = call(&workspace, ME, "http.fetch", &url("127.0.0.1")).expect("fetched");
    assert_eq!((fetched["status"].as_u64(), fetched["body"].as_str()), (Some(200), Some("hi")));
    let followed = call(&workspace, ME, "http.fetch", &url("localhost")).expect("a redirect inside is followed");
    assert_eq!((followed["body"].as_str(), followed["url"].as_str()), (Some("there"), Some(&*format!("http://127.0.0.1:{port}/b"))));
    let mut post = url("127.0.0.1");
    post["body"] = json!("{}");
    assert_eq!(call(&workspace, ME, "http.request", &post).expect("asked")["status"], 200);

    let streams = Streams::default();
    let fence = Fence::of(&[]).owned_by(ME);
    let reach = Reach { workspace: &workspace, fence, streams: Some(&streams), deadline: None };
    let open = super::super::call(&reach, "http.stream.open", &url("127.0.0.1")).expect("opened");
    assert_eq!(super::super::call(&reach, "http.stream.next", &open["id"]).expect("next")["data"], "one");
    let asked = served.join().expect("served");
    assert_eq!(asked[3], "POST /a HTTP/1.1");
}

#[test]
fn nothing_else_on_this_machine_or_off_it_is_reached_in_plain_http() {
    let (_dir, workspace) = workspace();
    let port = started(&workspace, ME);
    let theirs = started(&workspace, Owner::Plugin("other"));
    let (open, unasked) = serving(0, Vec::new());
    unasked.join().expect("closed");
    let refused = |owner: Owner<'_>, url: String| {
        for function in ["http.fetch", "http.request", "http.stream.open"] {
            let answer = call(&workspace, owner, function, &json!({ "url": url }));
            assert!(answer.as_ref().is_err_and(|why| why.contains("declared it reaches")), "{function} {url}: {answer:?}");
        }
    };
    refused(ME, format!("http://127.0.0.1:{theirs}/"));
    refused(ME, format!("http://127.0.0.1:{open}/"));
    refused(ME, "http://127.0.0.1/".into());
    refused(ME, format!("http://10.0.0.1:{port}/"));
    refused(ME, format!("http://example.test:{port}/"));
    refused(ME, format!("http://127.0.0.2:{port}/"));
    refused(ME, format!("http://[::1]:{port}/"));
    refused(ME, format!("http://localhost.example.test:{port}/"));
    refused(ME, format!("https://127.0.0.1:{port}/"));
    refused(Owner::Plugin("other"), format!("http://127.0.0.1:{port}/"));
    refused(Owner::Script("me"), format!("http://127.0.0.1:{port}/"));
    refused(Owner::Nobody, format!("http://127.0.0.1:{port}/"));
    call(&workspace, ME, "process.stop", &json!({ "key": "served" })).expect("stopped");
    refused(ME, format!("http://127.0.0.1:{port}/"));
}

#[test]
fn another_session_of_the_plugin_does_not_reach_a_process_that_is_not_shared() {
    let (dir, one) = workspace();
    let port = started(&one, ME);
    let mut other = Workspace::new(dir.path());
    other.services.plugins.clone_from(&one.services.plugins);
    let streams = Streams::default();
    let fence = Fence::of(&[]).owned_by(ME);
    let reach = Reach { workspace: &other, fence, streams: Some(&streams), deadline: None };
    assert_eq!(own(&reach, &format!("http://127.0.0.1:{port}/")), None);
}

#[test]
fn a_redirect_out_of_the_plugin_s_server_is_refused_and_never_asked() {
    let (_dir, workspace) = workspace();
    let port = started(&workspace, ME);
    let outside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("outside");
    outside.set_nonblocking(true).expect("nonblocking");
    let target = format!("http://127.0.0.1:{}/x", outside.local_addr().expect("address").port());
    let targets = [target.as_str(), "https://example.test/", "//example.test/x", "file:///etc/hosts"];
    let answers = targets.iter().flat_map(|target| vec![redirect(target); 3]).collect();
    let (_, served) = serving(port, answers);
    for target in targets {
        for function in ["http.fetch", "http.request", "http.stream.open"] {
            let answer = call(&workspace, ME, function, &json!({ "url": format!("http://127.0.0.1:{port}/a") }));
            assert!(answer.as_ref().is_err_and(|why| why.contains("not followed")), "{function} {target}: {answer:?}");
        }
    }
    served.join().expect("served");
    assert!(outside.accept().is_err(), "the other server is never asked");
}

#[test]
fn a_hook_s_request_ends_with_its_time() {
    let (_dir, workspace) = workspace();
    let port = started(&workspace, ME);
    let _silent = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("bind");
    let streams = Streams::default();
    let fence = Fence::of(&[]).owned_by(ME);
    let deadline = Some(Instant::now() + std::time::Duration::from_millis(200));
    let reach = Reach { workspace: &workspace, fence, streams: Some(&streams), deadline };
    let began = Instant::now();
    let asked = json!({ "url": format!("http://127.0.0.1:{port}/") });
    let answer = super::super::call(&reach, "http.request", &asked);
    assert!(answer.is_err_and(|why| why.contains("no answer in")) && began.elapsed() < std::time::Duration::from_secs(5));
}
