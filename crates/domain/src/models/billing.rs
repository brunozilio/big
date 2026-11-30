use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

const MICROS: f64 = 1_000_000.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Basis {
    #[default]
    Unknown,
    Api,
    Subscription,
    Mixed,
}

impl Basis {
    pub fn of(recorded: &str) -> Self {
        let recorded = recorded.trim().to_ascii_lowercase();
        if recorded.starts_with("subscription") {
            Self::Subscription
        } else if recorded.starts_with("api") {
            Self::Api
        } else if recorded == "mixed" {
            Self::Mixed
        } else {
            Self::Unknown
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Unknown => "",
            Self::Api => "api",
            Self::Subscription => "subscription",
            Self::Mixed => "mixed",
        }
    }

    pub fn joined(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, other) => other,
            (kept, Self::Unknown) => kept,
            (kept, other) if kept == other => kept,
            _ => Self::Mixed,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cost {
    pub known_micros: u64,
    pub unpriced_calls: u64,
    pub basis: Basis,
}

impl Cost {
    pub fn priced(usd: Option<f64>, basis: Basis) -> Self {
        match usd {
            Some(usd) => Self { known_micros: micros(usd), unpriced_calls: 0, basis },
            None => Self { known_micros: 0, unpriced_calls: 1, basis },
        }
    }

    pub fn of(usage: &ModelUsage) -> Self {
        Self::priced(usage.estimated_cost_usd, Basis::of(&usage.basis))
    }

    pub fn add(&mut self, other: Self) {
        self.known_micros = self.known_micros.saturating_add(other.known_micros);
        self.unpriced_calls = self.unpriced_calls.saturating_add(other.unpriced_calls);
        self.basis = self.basis.joined(other.basis);
    }

    pub fn plus(mut self, other: Self) -> Self {
        self.add(other);
        self
    }

    pub fn known_usd(&self) -> f64 {
        self.known_micros as f64 / MICROS
    }

    pub const fn is_partial(&self) -> bool {
        self.unpriced_calls > 0
    }
}

pub fn micros(usd: f64) -> u64 {
    if usd.is_finite() && usd > 0.0 { (usd * MICROS).round() as u64 } else { 0 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenRates {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}
impl TokenRates {
    pub fn estimate(self, input: u64, output: u64, cache_read: u64, cache_write: u64) -> f64 {
        let micro = u128::from(input) * u128::from(self.input)
            + u128::from(output) * u128::from(self.output)
            + u128::from(cache_read) * u128::from(self.cache_read)
            + u128::from(cache_write) * u128::from(self.cache_write);
        micro as f64 / 1_000_000_000_000.0
    }
}

pub fn searches_cost(micro_per_search: u64, searches: u64) -> f64 {
    (u128::from(micro_per_search) * u128::from(searches)) as f64 / 1_000_000.0
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalityTokens {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub cache_read: u64,
}

pub type Modalities = BTreeMap<String, ModalityTokens>;
pub type CacheWrites = BTreeMap<String, u64>;

pub fn add_cache_writes(into: &mut CacheWrites, more: &CacheWrites) {
    for (lifetime, tokens) in more {
        *into.entry(lifetime.clone()).or_default() += tokens;
    }
}

pub fn add_modalities(into: &mut Modalities, more: &Modalities) {
    for (name, tokens) in more {
        let kept = into.entry(name.clone()).or_default();
        kept.input += tokens.input;
        kept.output += tokens.output;
        kept.cache_read += tokens.cache_read;
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelUsage {
    pub model: String,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    #[serde(default)]
    pub searches: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modalities: Option<Box<Modalities>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_writes: Option<Box<CacheWrites>>,
    pub estimated_cost_usd: Option<f64>,
    pub basis: String,
    pub price_date: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub way: Option<Box<UsageWay>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    #[serde(default, flatten)]
    pub attribution: crate::origin::Attribution,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageWay {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl UsageWay {
    pub fn of(key: &str, name: Option<String>) -> Option<Box<Self>> {
        let key = key.trim();
        (!key.is_empty()).then(|| Box::new(Self { key: key.to_owned(), name }))
    }
}

impl ModelUsage {
    pub fn way_key(&self) -> &str {
        self.way.as_ref().map_or("", |way| way.key.as_str())
    }

    pub fn way_name(&self) -> Option<&str> {
        self.way.as_ref().and_then(|way| way.name.as_deref()).map(str::trim).filter(|name| !name.is_empty())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionUsage {
    pub models: Vec<ModelUsage>,
}

impl SessionUsage {
    pub fn add(&mut self, call: &ModelUsage) {
        let Some(kept) = self.models.iter_mut().find(|kept| kept.model == call.model) else {
            return self.models.push(call.clone());
        };
        kept.input += call.input;
        kept.output += call.output;
        kept.cache_read += call.cache_read;
        kept.cache_write += call.cache_write;
        kept.searches += call.searches;
        if let Some(more) = &call.modalities {
            add_modalities(kept.modalities.get_or_insert_default(), more);
        }
        if let Some(more) = &call.cache_writes {
            add_cache_writes(kept.cache_writes.get_or_insert_default(), more);
        }
        kept.estimated_cost_usd = match (kept.estimated_cost_usd, call.estimated_cost_usd) {
            (None, None) => None,
            (kept, call) => Some(kept.unwrap_or(0.0) + call.unwrap_or(0.0)),
        };
    }
}

pub fn cache_hit_rate(usage: &ModelUsage) -> Option<f64> {
    let prompt = usage.input + usage.cache_read + usage.cache_write;
    (prompt > 0).then(|| usage.cache_read as f64 / prompt as f64)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanUsage {
    pub plan: Option<String>,
    pub windows: Vec<PlanWindow>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanWindow {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    pub resets_at: Option<String>,
    #[serde(default)]
    pub starts_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlanLimits {
    Known(PlanUsage),
    Unsupported,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountLimits {
    pub provider: crate::ModelProvider,
    pub account: String,
    pub limits: PlanLimits,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(model: &str, input: u64, cache_read: u64, cost: Option<f64>) -> ModelUsage {
        ModelUsage {
            rule: None,
            way: None,
            model: model.into(),
            input,
            output: 10,
            cache_read,
            cache_write: 0,
            searches: 1,
            modalities: None,
            cache_writes: None,
            estimated_cost_usd: cost,
            basis: String::new(),
            price_date: String::new(),
            provider: String::new(),
            account: String::new(),
            attribution: crate::origin::Attribution::default(),
        }
    }

    #[test]
    fn a_session_adds_up_its_calls_per_model() {
        let mut session = SessionUsage::default();
        session.add(&call("opus", 100, 900, Some(0.5)));
        session.add(&call("haiku", 50, 0, None));
        session.add(&call("opus", 100, 900, Some(0.25)));
        assert_eq!(session.models.len(), 2);
        let opus = &session.models[0];
        assert_eq!((opus.model.as_str(), opus.input, opus.output, opus.cache_read), ("opus", 200, 20, 1800));
        assert_eq!(opus.estimated_cost_usd, Some(0.75));
        assert_eq!(session.models[1].estimated_cost_usd, None, "an unpriced model stays unpriced");
    }

    #[test]
    fn a_search_costs_its_price_on_top_of_tokens() {
        assert_eq!(searches_cost(10_000, 3), 0.03);
        let mut session = SessionUsage::default();
        session.add(&call("opus", 1, 0, Some(0.01)));
        session.add(&call("opus", 1, 0, Some(0.01)));
        assert_eq!(session.models[0].searches, 2);
    }

    #[test]
    fn the_tokens_of_each_modality_add_up_and_stay_out_of_the_record_when_there_are_none() {
        let heard = |input: u64| ModelUsage {
            modalities: Some(Box::new([("audio".to_owned(), ModalityTokens { input, output: 1, cache_read: 2 })].into())),
            ..call("m", 100, 0, None)
        };
        let mut session = SessionUsage::default();
        session.add(&call("m", 1, 0, None));
        session.add(&heard(10));
        session.add(&heard(20));
        let audio = session.models[0].modalities.as_ref().and_then(|found| found.get("audio").copied());
        assert_eq!(audio, Some(ModalityTokens { input: 30, output: 2, cache_read: 4 }));
        let written = |usage: &ModelUsage| serde_json::to_value(usage).expect("json");
        assert!(written(&call("m", 1, 0, None)).get("modalities").is_none());
        assert_eq!(serde_json::from_value::<ModelUsage>(written(&heard(10))).expect("back"), heard(10));
    }

    #[test]
    fn the_cache_writes_of_each_lifetime_add_up_and_stay_out_of_the_record_when_there_are_none() {
        let wrote = |long: u64| ModelUsage {
            cache_writes: Some(Box::new([("short".to_owned(), 1), ("long".to_owned(), long)].into())),
            ..call("m", 100, 0, None)
        };
        let mut session = SessionUsage::default();
        session.add(&call("m", 1, 0, None));
        session.add(&wrote(10));
        session.add(&wrote(20));
        let kept = session.models[0].cache_writes.as_deref().cloned().unwrap_or_default();
        assert_eq!(kept, [("short".to_owned(), 2), ("long".to_owned(), 30)].into());
        let written = |usage: &ModelUsage| serde_json::to_value(usage).expect("json");
        assert!(written(&call("m", 1, 0, None)).get("cache_writes").is_none());
        assert_eq!(serde_json::from_value::<ModelUsage>(written(&wrote(10))).expect("back"), wrote(10));
    }

    #[test]
    fn a_cost_keeps_what_is_known_apart_from_the_calls_without_a_price() {
        let priced = |cost: f64| ModelUsage { basis: "subscription".into(), ..call("opus", 1, 0, Some(cost)) };
        let mut cost = Cost::default();
        cost.add(Cost::of(&priced(0.5)));
        cost.add(Cost::of(&priced(0.25)));
        cost.add(Cost::of(&call("local", 1, 0, None)));
        assert_eq!((cost.known_micros, cost.unpriced_calls), (750_000, 1));
        assert!(cost.is_partial());
        assert!((cost.known_usd() - 0.75).abs() < f64::EPSILON);
        assert_eq!(cost.basis, Basis::Subscription);
        assert_eq!(cost.plus(Cost::priced(Some(0.1), Basis::Api)).basis, Basis::Mixed);
    }

    #[test]
    fn the_basis_reads_both_the_declared_word_and_the_older_recorded_label() {
        assert_eq!(Basis::of("subscription-api-equivalent"), Basis::Subscription);
        assert_eq!(Basis::of("api-reference-estimate"), Basis::Api);
        assert_eq!(Basis::of(Basis::Api.label()), Basis::Api);
        assert_eq!(Basis::of(""), Basis::Unknown);
    }

    #[test]
    fn a_recorded_call_without_an_origin_reads_as_a_step_and_keeps_its_item_when_it_has_one() {
        let old: ModelUsage = serde_json::from_str(
            r#"{"model":"m","input":1,"output":1,"cache_read":0,"cache_write":0,"estimated_cost_usd":null,"basis":"","price_date":""}"#,
        )
        .expect("old record");
        assert_eq!(old.attribution, crate::origin::Attribution::default());
        let summary = ModelUsage {
            attribution: crate::origin::Attribution::of_step("i1", "develop", crate::origin::Origin::Summary),
            ..old
        };
        let json = serde_json::to_value(&summary).expect("json");
        let read = (json["origin"].as_str(), json["item"].as_str(), json["step"].as_str());
        assert_eq!(read, (Some("summary"), Some("i1"), Some("develop")));
        assert_eq!(serde_json::from_value::<ModelUsage>(json).expect("back"), summary);
    }

    #[test]
    fn the_cache_hit_rate_is_the_share_of_prompt_tokens_read_from_cache() {
        assert_eq!(cache_hit_rate(&call("opus", 100, 900, None)), Some(0.9));
        assert_eq!(cache_hit_rate(&call("opus", 0, 0, None)), None);
    }
}
