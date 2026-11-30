use domain::Access;
use serde_json::Value;

use super::{Call, Config, Page, Provider, ProviderError};

#[derive(Debug)]
pub struct Stand {
    pub id: &'static str,
    pub name: &'static str,
    pub access: Access,
    pub rank: u8,
}

pub static KEYED: Stand = Stand { id: "keyed", name: "Keyed", access: Access::Key, rank: 200 };
pub static KEYED_TOO: Stand = Stand { id: "keyed-too", name: "Keyed Too", access: Access::Key, rank: 201 };
pub static BROWSER: Stand =
    Stand { id: "browser-sub", name: "Browser Subscription", access: Access::Browser, rank: 202 };
pub static DEVICE: Stand = Stand { id: "device-sub", name: "Device Subscription", access: Access::Code, rank: 203 };
pub static FAMILY: Stand = Stand { id: "family-key", name: "Family Key", access: Access::Key, rank: 204 };

pub const METERED_WAY: &str = "metered";

const FAMILY_OWNS: &[&str] = &["acme-"];
const FAMILY_ALIASES: [(&str, &str); 3] =
    [("haiku", "acme-haiku-5-5"), ("sonnet", "acme-sonnet-5-5"), ("opus", "acme-opus-5-5")];

impl Stand {
    fn family(&self) -> bool {
        std::ptr::eq(self, &FAMILY)
    }
}

pub fn install() {
    crate::providers::install(&[&KEYED, &KEYED_TOO, &BROWSER, &DEVICE, &FAMILY]);
}

impl Provider for Stand {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn access(&self) -> Access {
        self.access
    }
    fn account_key(&self, config: &Config) -> Option<String> {
        let auth = config.auth.as_ref().filter(|_| std::ptr::eq(self, &DEVICE));
        auth.and_then(|tokens| tokens.subject.clone())
    }
    fn rank(&self) -> u8 {
        self.rank
    }
    fn owns(&self) -> &[&'static str] {
        if self.family() { FAMILY_OWNS } else { &[] }
    }
    fn alias(&self, name: &str) -> Option<&'static str> {
        FAMILY_ALIASES.iter().find(|(short, _)| self.family() && *short == name).map(|(_, full)| *full)
    }
    fn tier_model(&self, tier: &str) -> Option<&'static str> {
        match (self.id, tier) {
            ("keyed-too", "main") => Some("big-too"),
            ("keyed-too", "small") => Some("mini-too"),
            (_, domain::model_roles::BACKGROUND) => self.alias("haiku"),
            _ => None,
        }
    }
    fn catalog_tiers(&self) -> bool {
        std::ptr::eq(self, &BROWSER)
    }
    fn tier_pick(&self, (tier, _): (&str, Option<&str>), _way: &str, models: &[domain::ModelOption]) -> Option<String> {
        let last = models.last().map(|model| model.id.clone());
        (std::ptr::eq(self, &BROWSER) && tier == "small").then_some(last).flatten()
    }
    fn serves_listed(&self) -> bool {
        std::ptr::eq(self, &BROWSER)
    }
    fn serves(&self, model: &str) -> bool {
        std::ptr::eq(self, &BROWSER) || crate::serves(self, model)
    }
    fn way_billing(&self, method: &str) -> Option<&crate::ways::WayBilling> {
        static METERED: std::sync::OnceLock<crate::ways::WayBilling> = std::sync::OnceLock::new();
        let declared = || {
            let rates = serde_json::json!({ "input": 1.0, "output": 2.0, "cacheRead": 0.5, "cacheWrite": { "short": 1.25, "long": 2.0 },
                "search": 0.25, "searchPer": "prompt", "modalities": { "audio": { "input": 3.0 } } });
            let usage = serde_json::json!({ "name": "Keyed Too API", "prices": { "model-b": rates }, "priceDate": "2026-11-29" });
            serde_json::from_value(usage).unwrap_or_default()
        };
        (self.id == "keyed-too" && method == METERED_WAY).then(|| METERED.get_or_init(declared))
    }
    fn handling(&self, _model: &str) -> domain::data_policy::Handling {
        let region = match self.id {
            "keyed" => Some("us-east-1".to_owned()),
            "keyed-too" => Some("eu-west-1".to_owned()),
            _ => None,
        };
        domain::data_policy::Handling { region, ..Default::default() }
    }
    fn slot(&self) -> u128 {
        0x7465_7374_0000_0000_0000_0000_0000_0000 + u128::from(self.rank)
    }
    fn window(&self) -> u64 {
        1000
    }
    fn base(&self, _config: &Config) -> String {
        format!("https://{}.test", self.id)
    }
    fn headers(&self, config: &Config) -> Vec<(String, String)> {
        vec![("authorization".into(), format!("Bearer {}", config.api_key))]
    }
    fn encode(&self, input: Value) -> Result<Value, ProviderError> {
        let url = format!("{}/chat", input["base"].as_str().unwrap_or_default());
        let config: Config = serde_json::from_value(input["config"].clone()).unwrap_or_default();
        Ok(serde_json::json!({ "url": url, "headers": self.headers(&config), "body": input["turn"] }))
    }
    fn frame(&self, input: Value) -> Result<Value, ProviderError> {
        Ok(serde_json::json!({ "state": input["state"], "out": input["frames"] }))
    }
    fn catalog(&self, config: &Config, after: &str) -> Call {
        Call::get(self, config, &format!("/models?after={after}"))
    }
    fn page(&self, _config: &Config, value: &Value) -> Result<Page, ProviderError> {
        let models = value["data"].as_array().ok_or_else(|| ProviderError::Invalid("no model array".into()))?;
        let models = models
            .iter()
            .filter_map(|item| item["id"].as_str())
            .map(|id| crate::catalog::option(self, id, id.to_owned()))
            .collect();
        Ok(Page { models, next: value["next"].as_str().map(str::to_owned) })
    }
}

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::sign_in::{Answer, Host, Listener};

#[derive(Debug, Default)]
pub struct Log {
    pub opened: Vec<(String, Option<String>)>,
    pub sent: Vec<(String, String)>,
    pub answered: Vec<String>,
    pub waits: Vec<std::time::Duration>,
}

#[derive(Debug, Default)]
pub struct ScriptedHost {
    replies: RefCell<VecDeque<(u16, String)>>,
    visits: Rc<RefCell<VecDeque<(String, String)>>>,
    pub log: Rc<RefCell<Log>>,
    count: RefCell<usize>,
    pub fields: serde_json::Value,
}

impl ScriptedHost {
    pub fn new(
        replies: impl IntoIterator<Item = (u16, String)>,
        visits: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) -> Self {
        Self {
            replies: RefCell::new(replies.into_iter().collect()),
            visits: Rc::new(RefCell::new(visits.into_iter().map(|(p, q)| (p.to_owned(), q.to_owned())).collect())),
            ..Self::default()
        }
    }

    fn reply(&self, url: &str, body: &str) -> Result<(u16, String), crate::ProviderError> {
        self.log.borrow_mut().sent.push((url.to_owned(), body.to_owned()));
        self.replies.borrow_mut().pop_front().ok_or_else(|| crate::ProviderError::Invalid("no reply scripted".into()))
    }
}

impl Host for ScriptedHost {
    fn post(
        &self,
        url: &str,
        _headers: &[(String, String)],
        body: &str,
    ) -> Result<(u16, String), crate::ProviderError> {
        self.reply(url, body)
    }
    fn get(&self, url: &str, _headers: &[(String, String)]) -> Result<(u16, String), crate::ProviderError> {
        self.reply(url, "")
    }
    fn open(&self, url: String, code: Option<String>) {
        self.log.borrow_mut().opened.push((url, code));
    }
    fn listen(&self, port: u16, path: &str) -> Result<Box<dyn Listener>, crate::ProviderError> {
        Ok(Box::new(ScriptedListener {
            port: if port == 0 { 7 } else { port },
            path: path.to_owned(),
            visits: self.visits.clone(),
            log: self.log.clone(),
        }))
    }
    fn random(&self, bytes: usize) -> Result<String, crate::ProviderError> {
        let mut count = self.count.borrow_mut();
        *count += 1;
        Ok(format!("r{}x{bytes}", *count))
    }
    fn fields(&self) -> serde_json::Value {
        self.fields.clone()
    }
    fn sleep(&self, duration: std::time::Duration) {
        self.log.borrow_mut().waits.push(duration);
    }
    fn now(&self) -> jiff::Timestamp {
        jiff::Timestamp::UNIX_EPOCH
    }
}

struct ScriptedListener {
    port: u16,
    path: String,
    visits: Rc<RefCell<VecDeque<(String, String)>>>,
    log: Rc<RefCell<Log>>,
}

impl Listener for ScriptedListener {
    fn redirect_uri(&self) -> String {
        format!("http://localhost:{}{}", self.port, self.path)
    }
    fn port(&self) -> u16 {
        self.port
    }
    fn next_by(&self, _key: &str, state: &str, others: &[&str]) -> Result<Box<dyn Answer>, crate::ProviderError> {
        self.next(state, others)
    }
    fn next(&self, _state: &str, _others: &[&str]) -> Result<Box<dyn Answer>, crate::ProviderError> {
        let (path, query) = self
            .visits
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| crate::ProviderError::Invalid("the sign-in timed out".into()))?;
        Ok(Box::new(ScriptedAnswer { path, query, log: self.log.clone() }))
    }
}

struct ScriptedAnswer {
    path: String,
    query: String,
    log: Rc<RefCell<Log>>,
}

impl Answer for ScriptedAnswer {
    fn path(&self) -> &str {
        &self.path
    }
    fn query(&self) -> &str {
        &self.query
    }
    fn code(&self) -> Result<String, crate::ProviderError> {
        url::form_urlencoded::parse(self.query.as_bytes())
            .find(|(key, _)| key == "code")
            .map(|(_, value)| value.into_owned())
            .ok_or_else(|| crate::ProviderError::Unauthorized("the sign-in returned no code".into()))
    }
    fn redirect(self: Box<Self>, to: &str) {
        self.log.borrow_mut().answered.push(format!("redirect {to}"));
    }
    fn finish(self: Box<Self>, result: Result<(), String>) {
        self.log.borrow_mut().answered.push(match result {
            Ok(()) => "done".to_owned(),
            Err(error) => format!("failed {error}"),
        });
    }
}
