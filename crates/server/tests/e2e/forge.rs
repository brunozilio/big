use std::sync::{Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use connectors::oauth::Dialect;
use connectors::{AccountOption, ActionError, AuthSpec, Credentials, DeviceApp, Http, Provider, ProviderDescriptor};
use domain::connection::{Capability, ProviderKey};
use serde_json::{Value, json};

pub const KEY: &str = "forge-fake";

#[derive(Debug, Default)]
pub struct State {
    pub pulls: Vec<Value>,
    pub runs: Vec<String>,
    pub ci_running: bool,
    pub merges: usize,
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

    pub fn ci_runs(&self) -> usize {
        self.state().runs.len()
    }

    pub fn finish_ci(&self, state: &str) {
        let mut kept = self.state();
        kept.ci_running = false;
        for run in &mut kept.runs {
            *run = state.to_owned();
        }
    }
}

fn open(state: &mut State, args: &Value) -> Value {
    if let Some(known) = state.pulls.iter().find(|pull| pull["head"] == args["head"]) {
        return known.clone();
    }
    let number = state.pulls.len() + 1;
    let pull = json!({ "ref": format!("o/r#{number}"), "number": number, "head": args["head"], "base": "main",
        "url": format!("https://code.test/o/r/{number}"), "state": "open" });
    state.pulls.push(pull.clone());
    pull
}

fn runs(state: &mut State) -> Value {
    if state.runs.is_empty() {
        let first = if state.ci_running { "running" } else { "passed" };
        state.runs.push(first.to_owned());
    }
    let listed: Vec<Value> =
        state.runs.iter().enumerate().map(|(at, run)| json!({ "ref": format!("run-{at}"), "state": run })).collect();
    Value::Array(listed)
}

fn run(state: &State, args: &Value) -> Result<Value, ActionError> {
    let reference = args["run"].as_str().unwrap_or_default();
    let at: usize = reference.trim_start_matches("run-").parse().map_err(|_| ActionError::permanent("no run"))?;
    let found = state.runs.get(at).ok_or_else(|| ActionError::permanent("no run"))?;
    Ok(json!({ "ref": reference, "state": found, "jobs": [] }))
}

fn answer(state: &mut State, action: &str, args: &Value) -> Result<Value, ActionError> {
    match action {
        "code.open_pull_request" => Ok(open(state, args)),
        "code.merge" => {
            state.merges += 1;
            Ok(json!({ "merged": true, "sha": "abc1234" }))
        }
        "pipelines.runs" => Ok(runs(state)),
        "pipelines.run" => run(state, args),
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

    async fn call(&self, _: &dyn Http, _: &Credentials, action: &str, args: &Value, _: &str) -> Result<Value, ActionError> {
        answer(&mut self.state(), action, args)
    }

    async fn accounts(&self, _: &dyn Http, _: &Credentials) -> Result<Vec<AccountOption>, ActionError> {
        Ok(Vec::new())
    }
}
