use std::sync::Arc;
use std::time::Duration;

use llm_providers::web_search::Hit;
use serde_json::json;

use super::{FINDER, PAGES, fixture};
use crate::model::http::{Http, ScriptedHttp};
use crate::model::{BoxFuture, CancellationToken, ModelError, Searched};
use crate::tools::{Network, Outcome, Tool, WebSearcher, Workspace};

type Answer = (u16, Vec<(String, String)>, String);

fn typed(content_type: Option<&str>, body: &str) -> Answer {
    let headers = content_type.map(|kind| vec![("content-type".to_owned(), kind.to_owned())]).unwrap_or_default();
    (200, headers, body.to_owned())
}

fn networked(http: Arc<dyn Http>) -> Workspace {
    let mut workspace = Workspace::new("/tmp");
    workspace.services.network = Some(Network(http));
    workspace
}

fn fetched(workspace: &Workspace, url: &str) -> Outcome {
    fixture(PAGES).run(&json!({ "url": url }), workspace)
}

#[test]
fn a_page_is_fetched_over_https_with_the_headers_asked_for_and_its_status_comes_back() {
    let http = Arc::new(ScriptedHttp::new(vec![(200, "<h1>Guide</h1>".to_owned()), (404, String::new())]));
    let workspace = networked(http.clone());
    let out = fetched(&workspace, "http://docs.dev/");
    assert_eq!((out.is_error, out.content.as_str()), (false, "200 https://docs.dev/\n<h1>Guide</h1>"));
    let accepted = json!({ "url": "https://docs.dev/a", "accept": "text/markdown" });
    assert_eq!(fixture(PAGES).run(&accepted, &workspace).content, "404 https://docs.dev/a\n");
    let accept = |at: usize| http.sent()[at].headers.iter().find(|(key, _)| key == "Accept").map(|(_, value)| value.clone());
    assert_eq!((accept(0), accept(1).as_deref()), (None, Some("text/markdown")));
    assert!(fetched(&workspace, "file:///etc/passwd").is_error);
}

const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Debug)]
struct Stalling {
    before_headers: bool,
    started: crossbeam_channel::Sender<()>,
    held_open: std::sync::Mutex<Vec<tokio::sync::mpsc::Sender<crate::model::http::Chunk>>>,
}

impl Http for Stalling {
    fn one_hop<'a>(
        &'a self,
        _url: &'a str,
        _headers: &'a [(String, String)],
        _body: Option<&'a str>,
        _cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<crate::model::http::Response, ModelError>> {
        let _ = self.started.send(());
        if self.before_headers {
            return Box::pin(std::future::pending());
        }
        let (sender, chunks) = tokio::sync::mpsc::channel(1);
        if let Ok(mut held) = self.held_open.lock() {
            held.push(sender);
        }
        let body = crate::model::http::Body::chunks(chunks);
        Box::pin(std::future::ready(Ok(crate::model::http::Response { status: 200, headers: Vec::new(), body })))
    }

    fn addresses(&self, _host: &str) -> Result<Vec<std::net::IpAddr>, String> {
        Ok(vec![std::net::IpAddr::from([93, 184, 216, 34])])
    }

    fn post(
        &self,
        _url: &str,
        _headers: &[(String, String)],
        _body: &str,
    ) -> Result<crate::model::http::Response, String> {
        Err("not used".into())
    }
}

fn ends_when_cancelled(
    workspace: Workspace,
    stalled: &crossbeam_channel::Receiver<()>,
    run: impl FnOnce(&Workspace) -> Outcome + Send + 'static,
) {
    let workspace = Arc::new(workspace);
    let running = Arc::clone(&workspace);
    let (ended, outcome) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = ended.send(run(&running));
    });
    stalled.recv_timeout(PATIENCE).expect("the call reached the stalled service");
    assert!(outcome.is_empty(), "a call that never answers cannot end before it is cancelled");
    workspace.stop.cancel();
    let out = outcome.recv_timeout(PATIENCE).expect("the cancelled call ended");
    assert!(out.is_error && out.content.contains("cancelled"), "{out:?}");
}

#[test]
fn a_stalled_fetch_ends_as_soon_as_the_run_is_cancelled() {
    for before_headers in [true, false] {
        let (started, stalled) = crossbeam_channel::unbounded();
        let stalling = Stalling { before_headers, started, held_open: std::sync::Mutex::new(Vec::new()) };
        ends_when_cancelled(networked(Arc::new(stalling)), &stalled, |workspace| {
            fetched(workspace, "https://slow.dev/")
        });
    }
}

#[test]
fn this_computer_and_its_network_are_out_of_reach() {
    let workspace = networked(Arc::new(ScriptedHttp::new(vec![(200, String::new())])));
    for url in ["https://localhost:8080/", "http://169.254.169.254/latest", "https://[::1]/", "https://10.0.0.2/"] {
        let out = fetched(&workspace, url);
        assert!(out.is_error && out.content.contains("private network"), "{url}: {out:?}");
    }
    let offline = fetched(&Workspace::new("/tmp"), "https://docs.rs/");
    assert!(offline.is_error && offline.content == "The web is not available to this run.", "{offline:?}");
}

#[test]
fn redirects_are_followed_and_a_body_past_the_cap_is_cut() {
    let http = Arc::new(ScriptedHttp::with_headers([
        ScriptedHttp::redirect("/docs/"),
        ScriptedHttp::redirect("http://other.dev/page"),
        ScriptedHttp::page("# Moved here"),
    ]));
    assert_eq!(fetched(&networked(http), "https://docs.dev/old").content, "200 https://other.dev/page\n# Moved here");
    let endless = "a".repeat(6 << 20);
    let out = fetched(&networked(Arc::new(ScriptedHttp::with_headers([typed(Some("text/plain"), &endless)]))), "https://big.dev/");
    assert!(!out.is_error && out.content.len() < endless.len(), "{}", out.content.len());
}

struct Account(Result<Vec<Hit>, ModelError>);

impl crate::model::Searcher for Account {
    fn search<'a>(&'a self, _query: &'a str, _cancel: &'a CancellationToken) -> BoxFuture<'a, Searched> {
        Box::pin(std::future::ready(Some(self.0.clone())))
    }
}

struct Stalled(crossbeam_channel::Sender<()>);

impl crate::model::Searcher for Stalled {
    fn search<'a>(&'a self, _query: &'a str, cancel: &'a CancellationToken) -> BoxFuture<'a, Searched> {
        Box::pin(async move {
            let _ = self.0.send(());
            cancel.cancelled().await;
            Some(Err(ModelError::Cancelled))
        })
    }
}

fn searched(workspace: &Workspace, query: &str) -> Outcome {
    fixture(FINDER).run(&json!({ "query": query }), workspace)
}

#[test]
fn a_stalled_search_ends_as_soon_as_the_run_is_cancelled() {
    let (started, stalled) = crossbeam_channel::unbounded();
    let mut workspace = Workspace::new("/tmp");
    workspace.services.search = Some(WebSearcher(Arc::new(Stalled(started))));
    ends_when_cancelled(workspace, &stalled, |workspace| searched(workspace, "rust"));
}

#[test]
fn an_account_s_hits_and_failure_reach_the_tool() {
    let hit = Hit { title: "Guide".into(), url: "https://docs.dev/".into(), snippet: "New.".into() };
    let with = |found| {
        let mut workspace = Workspace::new("/tmp");
        workspace.services.search = Some(WebSearcher(Arc::new(Account(found))));
        searched(&workspace, "guide").content
    };
    let found = with(Ok(vec![hit]));
    assert!(found.contains("Guide") && found.contains("https://docs.dev/") && found.contains("New."), "{found}");
    assert!(with(Err(ModelError::Unauthorized("HTTP 403".into()))).contains("HTTP 403"));
}
