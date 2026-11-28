use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use connectors::oauth::Dialect;
use connectors::{AccountOption, ActionError, AuthSpec, Credentials, DeviceApp, Http, Provider, ProviderDescriptor};
use domain::connection::{Capability, ProviderKey};
use serde_json::{Value, json};

pub const KEY: &str = "forge-fake";
pub const REPO: &str = "acme/app";
const CI: &str = "ci";
const DEPLOY: &str = "deploy";

#[derive(Debug, Clone)]
pub struct Pull {
    pub repo: String,
    pub reference: String,
    pub number: usize,
    pub head: String,
    pub base: String,
    pub title: String,
    pub state: String,
    pub sha: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Review {
    pub pr: String,
    pub verdict: String,
    pub body: String,
    pub lines: Vec<Value>,
}

#[derive(Debug, Clone)]
pub struct Thread {
    pub id: String,
    pub pr: String,
    pub path: Value,
    pub line: Value,
    pub body: Value,
    pub resolved: bool,
}

#[derive(Debug, Clone)]
pub struct Run {
    pub repo: String,
    pub pipeline: String,
    pub head: String,
    pub state: String,
}

#[derive(Debug, Default)]
pub struct State {
    pub pulls: Vec<Pull>,
    pub runs: Vec<Run>,
    pub ci: VecDeque<String>,
    pub ci_running: bool,
    pub merges: usize,
    pub reviews: Vec<Review>,
    pub threads: Vec<Thread>,
    pub resolved: Vec<String>,
    pub deploy_reviews: Vec<String>,
    pub deploy_comments: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Forge {
    state: Mutex<State>,
}

impl Forge {
    pub fn leaked() -> &'static Forge {
        Box::leak(Box::new(Forge::default()))
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn pulls_created(&self) -> usize {
        self.state().pulls.len()
    }

    pub fn pulls_of(&self, repo: &str) -> usize {
        self.state().pulls.iter().filter(|pull| pull.repo == repo).count()
    }

    pub fn ci_runs(&self) -> usize {
        self.state().runs.iter().filter(|run| run.pipeline == CI).count()
    }

    pub fn fail_next_ci(&self) {
        self.state().ci.push_back("failed".into());
    }

    pub fn finish_ci(&self, state: &str) {
        let mut kept = self.state();
        kept.ci_running = false;
        for run in kept.runs.iter_mut().filter(|run| run.pipeline == CI && run.state == "running") {
            state.clone_into(&mut run.state);
        }
    }

    pub fn close_pull(&self, reference: &str) {
        let mut kept = self.state();
        if let Some(pull) = kept.pulls.iter_mut().find(|pull| pull.reference == reference) {
            pull.state = "closed".into();
        }
    }

    pub fn approve_deploy(&self) {
        let mut kept = self.state();
        for run in kept.runs.iter_mut().filter(|run| run.pipeline == DEPLOY && run.state == "waiting") {
            run.state = "passed".into();
        }
    }

    pub fn reviews(&self) -> Vec<Review> {
        self.state().reviews.clone()
    }

    pub fn open_threads(&self) -> Vec<String> {
        self.state().threads.iter().filter(|thread| !thread.resolved).map(|thread| thread.id.clone()).collect()
    }
}

fn text<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args[name].as_str().filter(|found| !found.is_empty())
}

fn repo_of(args: &Value) -> String {
    text(args, "repo").unwrap_or(REPO).to_owned()
}

fn pull_json(pull: &Pull, created: bool) -> Value {
    json!({
        "ref": pull.reference, "repo": pull.repo, "number": pull.number, "state": pull.state,
        "url": format!("https://code.test/{}/pull/{}", pull.repo, pull.number), "head": pull.head, "base": pull.base,
        "title": pull.title, "created": created, "merged": pull.state == "merged",
    })
}

fn find<'a>(state: &'a mut State, args: &Value) -> Result<&'a mut Pull, ActionError> {
    let wanted = text(args, "pr").unwrap_or_default().to_owned();
    state
        .pulls
        .iter_mut()
        .find(|pull| pull.reference == wanted)
        .ok_or_else(|| ActionError::permanent("no pull request"))
}

fn open(state: &mut State, args: &Value) -> Value {
    let (repo, head) = (repo_of(args), text(args, "head").unwrap_or_default().to_owned());
    let base = text(args, "base").unwrap_or("main").to_owned();
    let known = state.pulls.iter().find(|pull| pull.repo == repo && pull.head == head && pull.base == base);
    if let Some(known) = known.filter(|pull| pull.state == "open") {
        return pull_json(known, false);
    }
    let number = state.pulls.iter().filter(|pull| pull.repo == repo).count() + 1;
    let title = text(args, "title").unwrap_or_default().to_owned();
    let reference = format!("{repo}#{number}");
    let pull = Pull { repo, reference, number, head, base, title, state: "open".into(), sha: None };
    state.pulls.push(pull.clone());
    pull_json(&pull, true)
}

fn merge(state: &mut State, args: &Value) -> Result<Value, ActionError> {
    let sha = format!("{:040x}", state.merges + 1);
    let pull = find(state, args)?;
    match pull.state.as_str() {
        "merged" => return Ok(json!({ "merged": true, "sha": pull.sha, "already": true })),
        "closed" => return Err(ActionError::permanent(format!("{} is closed", pull.reference))),
        _ => {}
    }
    pull.state = "merged".into();
    pull.sha = Some(sha.clone());
    let repo = pull.repo.clone();
    state.merges += 1;
    state.runs.push(Run { repo, pipeline: DEPLOY.into(), head: sha.clone(), state: "waiting".into() });
    Ok(json!({ "merged": true, "sha": sha }))
}

fn review(state: &mut State, args: &Value) -> Value {
    let pr = text(args, "pr").unwrap_or_default().to_owned();
    let verdict = text(args, "verdict").unwrap_or("comment").to_owned();
    let lines = args["lines"].as_array().cloned().unwrap_or_default();
    if verdict != "approve" {
        for line in &lines {
            let id = format!("T{}", state.threads.len() + 1);
            let (path, at, body) = (line["path"].clone(), line["line"].clone(), line["body"].clone());
            state.threads.push(Thread { id, pr: pr.clone(), path, line: at, body, resolved: false });
        }
    }
    let body = text(args, "body").unwrap_or_default().to_owned();
    state.reviews.push(Review { pr, verdict: verdict.clone(), body, lines });
    json!({ "id": format!("R{}", state.reviews.len()), "verdict": verdict, "created": true })
}

fn threads(state: &State, args: &Value) -> Value {
    let pr = text(args, "pr").unwrap_or_default();
    let listed: Vec<Value> = state
        .threads
        .iter()
        .filter(|thread| thread.pr == pr)
        .map(|thread| {
            json!({ "thread": thread.id, "path": thread.path, "line": thread.line, "body": thread.body,
                "resolved": thread.resolved, "outdated": false, "author": "você" })
        })
        .collect();
    Value::Array(listed)
}

fn resolve(state: &mut State, args: &Value) -> Value {
    let id = text(args, "thread").unwrap_or_default().to_owned();
    if let Some(thread) = state.threads.iter_mut().find(|thread| thread.id == id) {
        thread.resolved = true;
    }
    if !state.resolved.contains(&id) {
        state.resolved.push(id.clone());
    }
    json!({ "thread": id, "resolved": true })
}

fn run_json(at: usize, run: &Run) -> Value {
    json!({ "ref": format!("run-{at}"), "state": run.state, "pipeline": run.pipeline, "head": run.head,
        "url": format!("https://code.test/{}/runs/{at}", run.repo), "jobs": [] })
}

fn listed(state: &State, repo: &str, head: &str, pipeline: &str) -> Value {
    let found = state.runs.iter().enumerate().rev();
    let chosen = found.filter(|(_, run)| run.repo == repo && run.head == head && run.pipeline == pipeline);
    Value::Array(chosen.map(|(at, run)| run_json(at, run)).collect())
}

fn runs(state: &mut State, args: &Value) -> Value {
    let (repo, head) = (repo_of(args), text(args, "ref").unwrap_or_default().to_owned());
    let deploys = listed(state, &repo, &head, DEPLOY);
    if deploys.as_array().is_some_and(|found| !found.is_empty()) {
        return deploys;
    }
    let first = if state.ci_running { "running".to_owned() } else { "passed".to_owned() };
    let outcome = state.ci.pop_front().unwrap_or(first);
    state.runs.push(Run { repo: repo.clone(), pipeline: CI.into(), head: head.clone(), state: outcome });
    listed(state, &repo, &head, CI)
}

fn run_at<'a>(state: &'a mut State, args: &Value) -> Result<(usize, &'a mut Run), ActionError> {
    let reference = text(args, "run").unwrap_or_default();
    let at: usize = reference.trim_start_matches("run-").parse().map_err(|_| ActionError::permanent("no run"))?;
    let found = state.runs.get_mut(at).ok_or_else(|| ActionError::permanent("no run"))?;
    Ok((at, found))
}

fn pending(state: &mut State, args: &Value) -> Result<Value, ActionError> {
    let (_, run) = run_at(state, args)?;
    if run.pipeline == DEPLOY && run.state == "waiting" {
        return Ok(json!([{ "id": "production", "environment": "production", "canApprove": true }]));
    }
    Ok(json!([]))
}

fn decide(state: &mut State, args: &Value) -> Result<Value, ActionError> {
    let decision = text(args, "decision").unwrap_or_default().to_owned();
    let comment = text(args, "comment").unwrap_or_default().to_owned();
    let (_, run) = run_at(state, args)?;
    run.state = if decision == "approved" { "passed" } else { "failed" }.into();
    state.deploy_reviews.push(decision.clone());
    state.deploy_comments.push(comment);
    Ok(json!({ "decision": decision, "deployments": args["deployments"] }))
}

fn answer(state: &mut State, action: &str, args: &Value) -> Result<Value, ActionError> {
    match action {
        "code.open_pull_request" => Ok(open(state, args)),
        "code.pull_request" => find(state, args).map(|pull| pull_json(pull, false)),
        "code.merge" => merge(state, args),
        "code.submit_review" => Ok(review(state, args)),
        "code.review_comments" => Ok(threads(state, args)),
        "code.resolve_thread" => Ok(resolve(state, args)),
        "code.files_diff" => Ok(json!([])),
        "pipelines.runs" => Ok(runs(state, args)),
        "pipelines.run" => run_at(state, args).map(|(at, run)| run_json(at, run)),
        "pipelines.job_log" => Ok(json!({ "text": "erro: um teste falhou" })),
        "pipelines.pending_deployments" => pending(state, args),
        "pipelines.review_deployment" => decide(state, args),
        other => Err(ActionError::permanent(format!("the fake forge does not know {other}"))),
    }
}

#[async_trait]
impl Provider for Forge {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            key: ProviderKey::from(KEY),
            name: "Forge".into(),
            logo: "<svg/>".into(),
            capabilities: vec![
                Capability::from(connectors::contracts::CODE),
                Capability::from(connectors::contracts::PIPELINES),
            ],
            auth: AuthSpec::Device(DeviceApp {
                client_id: "c".into(),
                client_secret: None,
                device_endpoint: "https://login.test/device".into(),
                token_endpoint: "https://login.test/token".into(),
                scopes: Vec::new(),
                start_fields: Vec::new(),
                dialect: Dialect::Form,
            }),
            actions: [connectors::contracts::code(), connectors::contracts::pipelines()].concat(),
        }
    }

    async fn call(
        &self,
        _: &dyn Http,
        _: &Credentials,
        action: &str,
        args: &Value,
        _: &str,
    ) -> Result<Value, ActionError> {
        answer(&mut self.state(), action, args)
    }

    async fn accounts(&self, _: &dyn Http, _: &Credentials) -> Result<Vec<AccountOption>, ActionError> {
        Ok(Vec::new())
    }
}
