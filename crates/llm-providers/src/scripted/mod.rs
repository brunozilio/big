mod bridge;
mod host;
mod sign_in;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, PoisonError};

use domain::billing::PlanUsage;
use domain::{Access, Language, ModelOption};
use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

pub use bridge::Script;
use bridge::{WRAPPER, wrapper};
use host::Local;

use crate::prices::Prices;
use crate::web_search::Hit;
use crate::{Call, Config, Host, Page, Provider, ProviderError, TokenRequest, Tokens};

pub const FOLDER: &str = "providers/";
pub const ENTRY: &str = "index.ts";

pub fn intern(text: &str) -> &'static str {
    static KNOWN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = known.iter().find(|known| **known == text) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
    known.push(leaked);
    leaked
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Declared {
    id: String,
    name: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    logo: String,
    #[serde(default)]
    access: Access,
    #[serde(default)]
    holder: Option<String>,
    #[serde(default)]
    shared: bool,
    #[serde(default)]
    rank: u8,
    #[serde(default)]
    slot: String,
    #[serde(default)]
    window: u64,
    #[serde(default)]
    wire: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    framing: String,
    #[serde(default)]
    small_model: Option<String>,
    #[serde(default)]
    tier_models: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    way_name: Value,
    #[serde(default)]
    serves_all: bool,
    #[serde(default)]
    needs: Vec<String>,
    #[serde(default)]
    later_discount: Option<f64>,
    #[serde(default)]
    prices: Prices,
    #[serde(default)]
    price_date: String,
    #[serde(default)]
    basis: Option<domain::billing::Basis>,
    #[serde(default)]
    search_price: Option<f64>,
    #[serde(default)]
    owns: Vec<String>,
    #[serde(default)]
    makers: Vec<(String, String)>,
    #[serde(default)]
    aliases: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    region: Value,
    #[serde(default)]
    data_handling: Value,
}

#[derive(Debug)]
pub struct ScriptedProvider {
    script: Script,
    functions: Vec<String>,
    id: &'static str,
    name: &'static str,
    label: &'static str,
    logo: &'static str,
    access: Access,
    holder: Option<&'static str>,
    shared: bool,
    rank: u8,
    slot: u128,
    window: u64,
    wire: &'static str,
    path: &'static str,
    framing: &'static str,
    small: Option<&'static str>,
    tiers: Vec<(String, &'static str)>,
    way_name: Value,
    billing: std::sync::OnceLock<Vec<(String, crate::ways::WayBilling)>>,
    serves_all: bool,
    needs: Vec<String>,
    later_discount: Option<f64>,
    prices: Prices,
    price_date: &'static str,
    basis: Option<domain::billing::Basis>,
    search_price: Option<u64>,
    owns: Vec<&'static str>,
    makers: Vec<(&'static str, &'static str)>,
    aliases: Vec<(String, &'static str)>,
    handling: domain::data_policy::Handling,
}

pub const SECTION: &str = "llm";

pub type Given<'a> = &'a (dyn Fn(&str) -> Map<String, Value> + Sync);

pub fn section_of(named: &str) -> String {
    content::config::subtable(SECTION, named)
}

fn data_of(config: &Map<String, Value>) -> Value {
    json!({
        "config": config,
        "brand": { "NAME": brand::NAME, "COMMAND": brand::COMMAND },
        "platform": { "os": std::env::consts::OS, "arch": std::env::consts::ARCH },
    })
}

fn script_of(modules: Vec<(String, String)>, named: &str, given: Given) -> Result<Script, String> {
    let section = section_of(named);
    let given = content::config::namespaced(given, SECTION, named);
    let mut script = Script { modules: Arc::new(modules), data: data_of(&given) };
    let local: Arc<dyn script::Host> = Arc::new(Local { provider: "" });
    let schema = script.invoke(content::config::EXPORT, json!({}), local).map_err(|error| error.to_string())?;
    if !schema.is_null() {
        script.data["config"] = Value::Object(content::config::applied(&section, &schema, &given)?);
    }
    Ok(script)
}

fn logo_of(root: Option<&std::path::Path>, folder: &str, logo: &str) -> String {
    if logo.trim_start().starts_with('<') || logo.is_empty() {
        return logo.to_owned();
    }
    content::bytes_in(root, &format!("{folder}{logo}"))
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

fn slot_of(text: &str) -> u128 {
    let digits: String = text.trim_start_matches("0x").chars().filter(|c| *c != '_').collect();
    u128::from_str_radix(&digits, 16).unwrap_or_default()
}

fn call_of(value: &Value) -> Option<Call> {
    let url = value["url"].as_str().filter(|url| !url.is_empty())?.to_owned();
    let headers = serde_json::from_value(value["headers"].clone()).unwrap_or_default();
    let body = value["body"].as_str().map(str::to_owned);
    Some(Call { url, headers, body })
}

impl ScriptedProvider {
    pub fn load(entry: &str) -> Result<ScriptedProvider, String> {
        ScriptedProvider::load_with(content::folder().as_deref(), entry, &content::config::read)
    }

    pub fn load_in(root: Option<&std::path::Path>, entry: &str) -> Result<ScriptedProvider, String> {
        ScriptedProvider::load_with(root, entry, &content::config::built)
    }

    pub fn load_with(root: Option<&std::path::Path>, entry: &str, given: Given) -> Result<ScriptedProvider, String> {
        let mut modules = content::modules_in(root, entry)?;
        modules.push((WRAPPER.to_owned(), wrapper(entry)));
        let folder = entry.rsplit_once('/').map_or(String::new(), |(folder, _)| format!("{folder}/"));
        let named = folder.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
        let script = script_of(modules, &named, given)?;
        let local: Arc<dyn script::Host> = Arc::new(Local { provider: "" });
        let declared = script.invoke("provider", json!({}), Arc::clone(&local)).map_err(|error| error.to_string())?;
        let declared: Declared = serde_json::from_value(declared).map_err(|error| format!("{entry}: {error}"))?;
        let functions = script.exported(local);
        let label = if declared.label.is_empty() { declared.name.clone() } else { declared.label.clone() };
        Ok(ScriptedProvider {
            script,
            functions,
            id: intern(&declared.id),
            name: intern(&declared.name),
            label: intern(&label),
            logo: intern(&logo_of(root, &folder, &declared.logo)),
            access: declared.access,
            holder: declared.holder.as_deref().map(str::trim).filter(|holder| !holder.is_empty()).map(intern),
            shared: declared.shared,
            rank: declared.rank,
            slot: slot_of(&declared.slot),
            window: declared.window,
            wire: intern(&declared.wire),
            path: intern(&declared.path),
            framing: intern(&declared.framing),
            small: declared.small_model.as_deref().map(intern),
            tiers: declared
                .tier_models
                .iter()
                .map(|(tier, model)| (tier.trim().to_ascii_lowercase(), model.trim()))
                .filter(|(tier, model)| !tier.is_empty() && !model.is_empty())
                .map(|(tier, model)| (tier, intern(model)))
                .collect(),
            billing: std::sync::OnceLock::new(),
            way_name: declared.way_name,
            serves_all: declared.serves_all,
            needs: declared.needs,
            later_discount: declared.later_discount.filter(|discount| (0.0..=1.0).contains(discount)),
            prices: declared.prices,
            price_date: intern(declared.price_date.trim()),
            basis: declared.basis,
            owns: declared.owns.iter().map(|prefix| intern(prefix)).collect(),
            makers: declared.makers.iter().map(|(word, logo)| (intern(word), intern(&logo_of(root, &folder, logo)))).collect(),
            aliases: declared.aliases.into_iter().map(|(short, full)| (short, intern(&full))).collect(),
            handling: crate::data_handling::read(&declared.region, &declared.data_handling),
            search_price: declared.search_price.filter(|usd| *usd >= 0.0).map(|usd| (usd * 1_000_000.0).round() as u64),
        })
    }

    pub fn settings(&self) -> &Value {
        &self.script.data["config"]
    }

    pub fn runs_here(&self) -> bool {
        self.needs.iter().all(|need| host::CAPABILITIES.contains(&need.as_str()))
    }

    fn offers(&self, function: &str) -> bool {
        self.functions.iter().any(|known| known == function)
    }

    fn local(&self) -> Arc<dyn script::Host> {
        Arc::new(Local { provider: self.id })
    }

    fn invoke(&self, function: &str, input: Value) -> Result<Value, ProviderError> {
        self.script.invoke(function, input, self.local())
    }

    fn read<T: DeserializeOwned>(&self, function: &str, input: Value) -> Result<T, ProviderError> {
        let value = self.invoke(function, input)?;
        serde_json::from_value(value)
            .map_err(|error| ProviderError::Invalid(format!("{} {function}: {error}", self.id)))
    }

    fn quiet<T: DeserializeOwned + Default>(&self, function: &str, input: Value) -> T {
        if !self.offers(function) {
            return T::default();
        }
        self.read(function, input).unwrap_or_else(|error| {
            tracing::error!(provider = self.id, function, %error, "a provider script failed");
            T::default()
        })
    }

    fn named(&self, function: &str, model: Option<&ModelOption>, fallback: &'static str) -> &'static str {
        if !self.offers(function) {
            return fallback;
        }
        let chosen: String = self.quiet(function, json!({ "model": model }));
        if chosen.is_empty() { fallback } else { intern(&chosen) }
    }

    fn own_tier(&self, tier: &str) -> Option<&'static str> {
        self.tiers.iter().find(|(name, _)| name == tier).map(|(_, model)| *model)
    }

    fn billings(&self) -> Vec<(String, crate::ways::WayBilling)> {
        let Value::Array(ways) = self.ways(Language::English) else { return Vec::new() };
        ways.iter()
            .filter_map(|way| {
                let key = way["key"].as_str().map(str::trim).filter(|key| !key.is_empty())?;
                Some((key.to_owned(), crate::ways::read_billing(way)?))
            })
            .collect()
    }

    fn optional_call(&self, function: &str, input: Value) -> Option<Call> {
        let value: Value = self.quiet(function, input);
        call_of(&value)
    }
}

pub fn discover() -> Vec<ScriptedProvider> {
    discover_with(content::folder().as_deref(), &content::config::read)
}

pub fn discover_in(root: Option<&std::path::Path>) -> Vec<ScriptedProvider> {
    discover_with(root, &content::config::built)
}

pub fn discover_with(root: Option<&std::path::Path>, given: Given) -> Vec<ScriptedProvider> {
    let entries = content::listed_in(root, FOLDER);
    let entries = entries.iter().filter(|path| {
        path.strip_prefix(FOLDER)
            .and_then(|rest| rest.strip_suffix(ENTRY))
            .is_some_and(|name| name.matches('/').count() == 1 && name.ends_with('/'))
    });
    let entries: Vec<&String> = entries.collect();
    let loaded = platform::parallel::ordered(&entries, |entry| ScriptedProvider::load_with(root, entry, given));
    let mut found: Vec<ScriptedProvider> = Vec::new();
    for (entry, loaded) in entries.into_iter().zip(loaded) {
        match loaded {
            Ok(provider) if !provider.runs_here() => tracing::debug!(entry, "a provider needs what this build lacks"),
            Ok(provider) if found.iter().all(|known| known.id != provider.id) => found.push(provider),
            Ok(provider) => tracing::error!(entry, id = provider.id, "a provider repeats another's id"),
            Err(error) => tracing::error!(%error, entry, "a provider could not be loaded"),
        }
    }
    found
}

impl Provider for ScriptedProvider {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn label(&self) -> &'static str {
        self.label
    }
    fn logo(&self) -> &'static str {
        self.logo
    }
    fn access(&self) -> Access {
        self.access
    }
    fn rank(&self) -> u8 {
        self.rank
    }
    fn slot(&self) -> u128 {
        self.slot
    }
    fn window(&self) -> u64 {
        self.window
    }
    fn wire(&self, model: Option<&ModelOption>) -> &'static str {
        self.named("wire", model, self.wire)
    }
    fn base(&self, config: &Config) -> String {
        self.quiet("base", json!({ "config": config }))
    }
    fn headers(&self, config: &Config) -> Vec<(String, String)> {
        self.quiet("headers", json!({ "config": config }))
    }
    fn path(&self, config: &Config, model: Option<&ModelOption>, body: &Value) -> String {
        if !self.offers("path") {
            return self.path.to_owned();
        }
        let chosen: String = self.quiet("path", json!({ "model": model, "config": config, "body": body }));
        if chosen.is_empty() { self.path.to_owned() } else { chosen }
    }
    fn shape(
        &self,
        model: Option<&ModelOption>,
        body: &mut Value,
        effort: &str,
        intent: &Value,
    ) -> Result<(), ProviderError> {
        if self.offers("shape") {
            *body =
                self.invoke("shape", json!({ "model": model, "body": body, "effort": effort, "intent": intent }))?;
        }
        Ok(())
    }
    fn catalog(&self, config: &Config, after: &str) -> Call {
        self.optional_call("catalog", json!({ "config": config, "after": after })).unwrap_or_else(|| Call {
            url: String::new(),
            headers: Vec::new(),
            body: None,
        })
    }
    fn page(&self, config: &Config, value: &Value) -> Result<Page, ProviderError> {
        let page: Value = self.read("page", json!({ "value": value, "config": config }))?;
        let models = serde_json::from_value(page["models"].clone())
            .map_err(|error| ProviderError::Invalid(format!("{} page: {error}", self.id)))?;
        let next = page["next"].as_str().map(str::to_owned);
        Ok(Page { models, next })
    }
    fn bare(&self, raw: &str) -> Config {
        if !self.offers("bare") {
            return Config { api_key: raw.trim().to_owned(), ..Config::default() };
        }
        self.quiet("bare", json!({ "raw": raw }))
    }
    fn check(&self, config: &Config) -> Result<(), ProviderError> {
        if self.offers("check") {
            self.invoke("check", json!({ "config": config }))?;
        }
        Ok(())
    }
    fn fields(&self, language: Language) -> Value {
        self.quiet("fields", json!({ "language": language.code() }))
    }
    fn holder(&self) -> Option<&'static str> {
        self.holder
    }
    fn shared(&self) -> bool {
        self.shared
    }
    fn ways(&self, language: Language) -> Value {
        self.quiet("ways", json!({ "language": language.code() }))
    }
    fn pasted(&self, method: &str, fields: &Value) -> Result<Config, ProviderError> {
        if !self.offers("connect") {
            return Err(ProviderError::Invalid(format!("{} has no way to sign in called {method}", self.name)));
        }
        let mut config: Config = self.read("connect", json!({ "method": method, "fields": fields }))?;
        method.trim().clone_into(&mut config.method);
        Ok(config)
    }
    fn bind(&self, config: &Config, body: &mut Value) {
        if self.offers("bind") {
            *body = self.quiet("bind", json!({ "config": config, "body": body }));
        }
    }
    fn serves(&self, model: &str) -> bool {
        if self.serves_all {
            return true;
        }
        crate::serves(self, model)
    }
    fn small_model(&self) -> Option<&'static str> {
        self.small.or_else(|| self.own_tier(domain::model_roles::SMALL))
    }
    fn tier_model(&self, tier: &str) -> Option<&'static str> {
        let tier = tier.trim().to_ascii_lowercase();
        self.own_tier(&tier).or_else(|| (tier == domain::model_roles::SMALL).then_some(self.small).flatten())
    }
    fn main_way_name(&self, language: Language) -> Option<String> {
        let said = match &self.way_name {
            Value::String(name) => name.as_str(),
            Value::Object(by) => {
                let of = |code: &str| by.get(code).and_then(Value::as_str).unwrap_or_default();
                Some(language.pick(of("en"), of("es"), of("pt"))).filter(|name| !name.trim().is_empty()).unwrap_or(of("en"))
            }
            _ => "",
        };
        (!said.trim().is_empty()).then(|| said.trim().to_owned())
    }
    fn way_billing(&self, method: &str) -> Option<&crate::ways::WayBilling> {
        let listed = self.billing.get_or_init(|| self.billings());
        listed.iter().find(|(key, _)| key == method.trim()).map(|(_, billing)| billing)
    }
    fn handling(&self, model: &str) -> domain::data_policy::Handling {
        if !self.offers("handling") {
            return self.handling.clone();
        }
        let declared: Value = self.quiet("handling", json!({ "name": model }));
        crate::data_handling::over(&self.handling, &declared)
    }
    fn owns(&self) -> &[&'static str] {
        &self.owns
    }
    fn makers(&self) -> &[(&'static str, &'static str)] {
        &self.makers
    }
    fn alias(&self, name: &str) -> Option<&'static str> {
        self.aliases.iter().find(|(short, _)| short == name).map(|(_, full)| *full)
    }
    fn later_discount(&self) -> Option<f64> {
        self.later_discount
    }
    fn prices(&self) -> &Prices {
        &self.prices
    }
    fn price_date(&self) -> &'static str {
        self.price_date
    }
    fn basis(&self) -> domain::billing::Basis {
        self.basis.unwrap_or_else(|| if self.access.subscription() { domain::billing::Basis::Subscription } else { domain::billing::Basis::Api })
    }
    fn search_price(&self) -> Option<u64> {
        self.search_price
    }
    fn batches(&self) -> bool {
        crate::batch::STEPS.iter().all(|step| self.offers(step))
    }
    fn batch(&self, step: &str, input: Value) -> Result<Value, ProviderError> {
        if !self.offers(step) {
            return Err(ProviderError::Invalid(format!("{} has no {step} for batches", self.name)));
        }
        self.invoke(step, input)
    }
    fn web_search(&self, model: &str) -> Option<Value> {
        let native: Value = self.quiet("webSearch", json!({ "name": model }));
        (!native.is_null()).then_some(native)
    }
    fn search(&self, config: &Config, query: &str) -> Option<Call> {
        self.optional_call("search", json!({ "config": config, "query": query }))
    }
    fn limits(&self, config: &Config) -> Option<Call> {
        self.optional_call("limits", json!({ "config": config }))
    }
    fn windows(&self, value: &Value, language: Language) -> Result<PlanUsage, ProviderError> {
        if !self.offers("windows") {
            return Err(ProviderError::Invalid(format!("{} does not report plan limits", self.name)));
        }
        self.read("windows", json!({ "value": value, "language": language.code() }))
    }
    fn hits(&self, value: &Value) -> Result<Vec<Hit>, ProviderError> {
        if !self.offers("hits") {
            return Err(ProviderError::Invalid(format!("{} has no web search of its own", self.name)));
        }
        self.read("hits", json!({ "value": value }))
    }
    fn tools_in_conversation(&self, model: &str) -> bool {
        self.quiet("toolsInConversation", json!({ "name": model }))
    }
    fn turn_headers(&self, model: Option<&ModelOption>, body: &Value) -> Vec<(String, String)> {
        self.quiet("turnHeaders", json!({ "model": model, "body": body }))
    }
    fn retries_after_refresh(&self, status: u16) -> bool {
        self.quiet("retriesAfterRefresh", json!({ "status": status }))
    }
    fn refusal(&self, status: u16, body: &str) -> Option<crate::Refusal> {
        self.quiet("refusal", json!({ "status": status, "body": body }))
    }
    fn framing(&self) -> &'static str {
        if self.framing.is_empty() { "ndjson" } else { self.framing }
    }
    fn frame(&self, state: &Value, frame: &Value) -> Result<Value, ProviderError> {
        if !self.offers("frame") {
            return Err(ProviderError::Invalid(format!("{} does not read stream frames", self.name)));
        }
        self.invoke("frame", json!({ "state": state, "frame": frame }))
    }
    fn finish(&self, config: &Config, models: Vec<ModelOption>) -> Vec<ModelOption> {
        if !self.offers("finish") {
            return models;
        }
        let input = json!({ "models": models, "config": config });
        self.read("finish", input).unwrap_or_else(|error| {
            tracing::error!(provider = self.id, %error, "a provider script failed to finish its catalog");
            models
        })
    }
    fn refresh(&self, previous: &Tokens) -> Option<TokenRequest> {
        let value: Value = self.quiet("refresh", json!({ "previous": previous }));
        let url = value["url"].as_str().filter(|url| !url.is_empty())?.to_owned();
        let content_type = intern(value["contentType"].as_str().unwrap_or("application/json"));
        Some(TokenRequest { url, content_type, body: value["body"].as_str().unwrap_or_default().to_owned() })
    }
    fn tokens(
        &self,
        status: u16,
        body: &str,
        previous: Option<&Tokens>,
        now: Timestamp,
    ) -> Result<Tokens, ProviderError> {
        if !self.offers("tokens") {
            return Err(ProviderError::Unauthorized(format!(
                "{} returned HTTP {status} and keeps no tokens",
                self.name
            )));
        }
        let input = json!({ "status": status, "body": body, "previous": previous, "now": now.to_string() });
        self.read("tokens", input)
    }
    fn sign_in(&self, host: &dyn Host) -> Result<Config, ProviderError> {
        if !self.offers("signIn") {
            return Err(ProviderError::Invalid(format!("{} connects with an API key", self.name)));
        }
        let config: Config = serde_json::from_value(sign_in::run(&self.script, Local { provider: self.id }, host)?)
            .map_err(|error| ProviderError::Invalid(format!("{} sign-in: {error}", self.id)))?;
        config.validate(self)?;
        Ok(config)
    }
}
