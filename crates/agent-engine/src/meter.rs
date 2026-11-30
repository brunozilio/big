use crate::RunGate;
use crate::model::{BoxFuture, CancellationToken, ModelApi, ModelError, OnDelta, Reply, TurnRequest};
use domain::billing::{Basis, Cost, ModelUsage, TokenRates};
use domain::origin::Attribution;
use domain::{EngineEvent, ModelProvider};
use llm_providers::model::Cache;
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
pub struct Ledger {
    costs: Mutex<Vec<Option<f64>>>,
}
impl Ledger {
    pub fn cost(&self) -> Option<f64> {
        self.costs.lock().ok()?.iter().copied().sum()
    }

    pub fn spent(&self) -> Result<Cost, ModelError> {
        let costs = self.costs.lock().map_err(|_| ModelError::Provider("usage ledger unavailable".into()))?;
        Ok(costs.iter().fold(Cost::default(), |spent, cost| spent.plus(Cost::priced(*cost, Basis::Unknown))))
    }
}
pub type Calls = Arc<dyn Fn(&TurnRequest, &Reply) + Send + Sync>;

pub struct Metered {
    pub api: Arc<dyn ModelApi>,
    pub ledger: Arc<Ledger>,
    pub provider: ModelProvider,
    pub gate: RunGate,
    pub model: domain::ModelOption,
    pub calls: Option<Calls>,
    pub budgets: Vec<domain::budget::Budget>,
    pub account: String,
    pub rule: Option<String>,
    pub attribution: Attribution,
    pub owner: String,
    pub agent: String,
}
impl ModelApi for Metered {
    fn turn<'a>(
        &'a self,
        request: &'a TurnRequest,
        on: OnDelta<'a>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Reply, ModelError>> {
        Box::pin(async move {
            if !self.budgets.is_empty() {
                let unpriced = domain::budget::Unpriced::configured();
                domain::budget::first_refusal(&self.budgets, self.ledger.spent()?, unpriced)
                    .map_err(ModelError::Quota)?;
            }
            let reply = self.api.turn(request, on, cancel).await?;
            self.record(request, &reply)?;
            Ok(reply)
        })
    }
}

struct Served {
    provider: ModelProvider,
    account: String,
    model: String,
    way: String,
    rule: Option<String>,
}

impl Metered {
    fn record(&self, request: &TurnRequest, reply: &Reply) -> Result<(), ModelError> {
        if let Some(calls) = &self.calls {
            calls(request, reply);
        }
        let served = self.served(request, reply);
        let u = &reply.usage;
        let provider = crate::providers::find(served.provider);
        let mut usage = ModelUsage {
            model: served.model.clone(),
            input: u.input,
            output: u.output,
            cache_read: u.cache_read,
            cache_write: u.cache_write,
            searches: u.searches,
            cache_writes: (!u.cache_writes.is_empty()).then(|| Box::new(u.cache_writes.clone())),
            modalities: (!u.modalities.is_empty()).then(|| Box::new(u.modalities.clone())),
            ..ModelUsage::default()
        };
        usage.way = domain::billing::UsageWay::of(&served.way, None);
        let on = llm_providers::today();
        let cost = estimate_cached(served.provider.id(), &usage, request.intent.cache, on);
        let discount =
            provider.filter(|_| reply.batched).and_then(|p| llm_providers::later_discount(p, &served.model, on));
        let cost = crate::model::intent::discounted(cost, request.intent, discount);
        self.ledger.costs.lock().map_err(|_| ModelError::Provider("usage ledger unavailable".into()))?.push(cost);
        let attribution = self.attribution(request);
        let basis = reply.basis.or_else(|| provider.map(|provider| provider.basis())).unwrap_or(Basis::Unknown);
        crate::spend_sink::charge(&self.owner, &self.agent, &attribution, Cost::priced(cost, basis));
        usage.estimated_cost_usd = cost;
        usage.basis = basis.label().into();
        usage.price_date =
            provider.map(|provider| llm_providers::price_date(provider, &served.way)).unwrap_or_default();
        usage.way = domain::billing::UsageWay::of(
            &served.way,
            provider.and_then(|provider| llm_providers::ways::shown_name(provider, &served.way)),
        );
        usage.rule = served.rule;
        usage.provider = served.provider.id().to_owned();
        usage.account = served.account;
        usage.attribution = attribution;
        self.gate.emit(spent_by(crate::agent::current::agent(), usage));
        Ok(())
    }

    fn attribution(&self, request: &TurnRequest) -> Attribution {
        request.intent.origin.map_or_else(|| self.attribution.clone(), |origin| self.attribution.as_origin(origin))
    }

    fn elsewhere(&self, request: &TurnRequest) -> Option<&'static str> {
        let known: Vec<&'static str> = crate::providers::all().iter().map(|provider| provider.id()).collect();
        let main = self.provider.id();
        let routed = domain::routing::route(&request.model, &known).provider;
        known.into_iter().find(|id| Some(*id) == routed && *id != main)
    }

    fn served(&self, request: &TurnRequest, reply: &Reply) -> Served {
        let via = reply.via.clone().unwrap_or_default();
        let routed = self.elsewhere(request);
        let provider = match (via.provider.trim(), routed) {
            ("", Some(other)) => ModelProvider::named(other),
            ("", None) => self.provider,
            (named, _) => ModelProvider::named(named),
        };
        let account = match (&reply.account, provider == self.provider) {
            (Some(account), _) => account.clone(),
            (None, true) => self.account.clone(),
            (None, false) => String::new(),
        };
        let model = if via.model.trim().is_empty() { request.model.clone() } else { via.model };
        let rule = via.rule.or_else(|| routed.is_none().then(|| self.rule.clone()).flatten());
        Served { provider, account, model, way: via.way, rule }
    }
}
pub fn estimate(provider: &str, usage: &ModelUsage, on: llm_providers::Day) -> Option<f64> {
    estimate_cached(provider, usage, Cache::default(), on)
}

pub fn estimate_cached(provider: &str, usage: &ModelUsage, cache: Cache, on: llm_providers::Day) -> Option<f64> {
    let provider = crate::providers::all().into_iter().find(|known| known.id() == provider)?;
    let way = usage.way_key();
    let searched =
        llm_providers::search_price(provider, way, &usage.model, on).map_or(0.0, |price| price.cost(usage.searches));
    let prompt = usage.input + usage.cache_read + usage.cache_write;
    let asked = llm_providers::Asked { prompt_tokens: prompt, cache, on };
    let text = llm_providers::priced_way(provider, way, &usage.model, asked)?;
    let of = |modality: &str| llm_providers::priced_modality(provider, way, (&usage.model, modality), asked);
    let write = |lifetime: &str| llm_providers::priced_cache_write(provider, way, (&usage.model, lifetime), asked);
    Some(tokens_cost(usage, text, of) + writes_cost(usage, text, write) + searched)
}

fn take(left: &mut u64, wanted: u64) -> u64 {
    let taken = wanted.min(*left);
    *left -= taken;
    taken
}

fn writes_cost(usage: &ModelUsage, text: TokenRates, of: impl Fn(&str) -> Option<u64>) -> f64 {
    let mut left = usage.cache_write;
    let mut cost = 0.0;
    for (lifetime, tokens) in usage.cache_writes.iter().flat_map(|found| found.iter()) {
        let rate = of(lifetime).unwrap_or(text.cache_write);
        cost += TokenRates { cache_write: rate, ..text }.estimate(0, 0, 0, take(&mut left, *tokens));
    }
    cost + text.estimate(0, 0, 0, left)
}

fn tokens_cost(usage: &ModelUsage, text: TokenRates, of: impl Fn(&str) -> Option<TokenRates>) -> f64 {
    let (mut input, mut output, mut cache_read) = (usage.input, usage.output, usage.cache_read);
    let mut cost = 0.0;
    for (name, tokens) in usage.modalities.iter().flat_map(|found| found.iter()) {
        let Some(rates) = of(name) else { continue };
        let own = [
            take(&mut input, tokens.input),
            take(&mut output, tokens.output),
            take(&mut cache_read, tokens.cache_read),
        ];
        cost += rates.estimate(own[0], own[1], own[2], 0);
    }
    cost + text.estimate(input, output, cache_read, 0)
}

fn spent_by(agent: Option<usize>, usage: ModelUsage) -> EngineEvent {
    let spent = EngineEvent::Usage(usage);
    match agent {
        Some(index) => EngineEvent::AgentEvent { index, event: Box::new(spent) },
        None => spent,
    }
}

impl std::fmt::Debug for Metered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Metered").field("provider", &self.provider).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use domain::budget::Budget;
    use domain::quota::{QuotaError, Scope};

    use super::*;
    use crate::boundary::EventSink;
    use crate::model::BlockingTurn;
    use crate::model::scripted::ScriptedModel;
    use crate::transcript::Block;

    struct Quiet;

    impl EventSink for Quiet {
        fn emit(&self, _run: domain::RunId, _event: EngineEvent) {}
    }

    #[test]
    fn a_sub_agent_s_spend_reaches_the_caller_wrapped_as_its_agent_s_event_and_still_counts() {
        let usage = ModelUsage { estimated_cost_usd: Some(0.25), ..ModelUsage::default() };
        assert_eq!(spent_by(None, usage.clone()), EngineEvent::Usage(usage.clone()));
        let wrapped = spent_by(Some(2), usage.clone());
        assert_eq!(wrapped, EngineEvent::AgentEvent { index: 2, event: Box::new(EngineEvent::Usage(usage)) });
        assert_eq!(domain::budget::spent(&wrapped).known_micros, 250_000);
    }

    fn metered(budget: Option<Budget>) -> Metered {
        let budgets = budget.into_iter().collect();
        Metered {
            api: Arc::new(ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("ok".into())])])),
            ledger: Arc::default(),
            provider: ModelProvider::named("scripted"),
            gate: RunGate::new(domain::RunId::new(), Arc::new(Quiet)),
            model: domain::ModelOption::new("m", "M"),
            calls: None,
            budgets,
            account: "a@x.io".into(),
            rule: None,
            attribution: Attribution::default(),
            owner: String::new(),
            agent: String::new(),
        }
    }

    #[test]
    fn a_call_is_charged_to_the_account_that_answered_or_else_the_first_one() {
        let meter = metered(None);
        let stop = CancellationToken::new();
        let request = TurnRequest {
            model: "m".into(),
            system: String::new(),
            messages: Vec::new(),
            tools: Vec::new(),
            effort: domain::Effort::Medium,
            max_tokens: 100,
            intent: Default::default(),
        };
        let reply = meter.api.turn_blocking(&request, &mut |_| {}, &stop).expect("reply");
        let served = meter.served(&request, &reply);
        assert_eq!((served.provider.id(), served.account.as_str()), ("scripted", "a@x.io"));
        let pooled = Reply { account: Some("b@x.io".into()), ..reply };
        assert_eq!(meter.served(&request, &pooled).account, "b@x.io");
    }

    fn spent(usd: f64) -> Cost {
        Cost::priced(Some(usd), Basis::Api)
    }

    #[test]
    fn a_spent_budget_stops_the_next_call_before_it_is_made() {
        let request = TurnRequest {
            model: "m".into(),
            system: String::new(),
            messages: Vec::new(),
            tools: Vec::new(),
            effort: domain::Effort::Medium,
            max_tokens: 100,
            intent: Default::default(),
        };
        let stop = CancellationToken::new();

        let used_up = metered(Some(Budget::session(1.0, spent(1.0))));
        let refused = used_up.turn_blocking(&request, &mut |_| {}, &stop).expect_err("refused");
        assert!(matches!(refused, ModelError::Quota(QuotaError::Budget { .. })), "{refused}");
        assert!(refused.to_string().contains("budget"), "{refused}");

        let within = metered(Some(Budget::session(1.0, spent(0.5))));
        assert!(within.turn_blocking(&request, &mut |_| {}, &stop).is_ok());
        assert!(metered(None).turn_blocking(&request, &mut |_| {}, &stop).is_ok());
    }

    #[test]
    fn with_unpriced_calls_blocked_a_call_without_a_price_stops_the_next_one() {
        assert_eq!(domain::budget::Unpriced::configured(), domain::budget::Unpriced::Block);
        let request = TurnRequest {
            model: "m".into(),
            system: String::new(),
            messages: Vec::new(),
            tools: Vec::new(),
            effort: domain::Effort::Medium,
            max_tokens: 100,
            intent: Default::default(),
        };
        let stop = CancellationToken::new();
        let meter = metered(Some(Budget::session(10.0, spent(0.5))));
        assert!(
            meter.turn_blocking(&request, &mut |_| {}, &stop).is_ok(),
            "the first call has nothing unpriced before it"
        );
        assert_eq!(meter.ledger.spent().expect("ledger").unpriced_calls, 1, "the scripted model has no price");
        let refused = meter.turn_blocking(&request, &mut |_| {}, &stop).expect_err("blocked");
        let ModelError::Quota(QuotaError::Budget { scope, spent, .. }) = &refused else {
            panic!("not a budget refusal: {refused:?}");
        };
        assert_eq!((*scope, spent.known_micros, spent.unpriced_calls), (Scope::Session, 500_000, 1));
        assert!(matches!(
            domain::FailureKind::from(&refused),
            domain::FailureKind::Budget { scope: Scope::Session, .. }
        ));
    }

    #[test]
    fn every_provider_with_a_price_table_declares_its_date_and_basis() {
        crate::providers::install_fixtures();
        let priced: Vec<_> =
            crate::providers::all().into_iter().filter(|provider| !provider.prices().is_empty()).collect();
        assert!(!priced.is_empty());
        for provider in priced {
            assert!(!provider.price_date().is_empty(), "{} declares no price date", provider.id());
            assert_ne!(provider.basis(), Basis::Unknown, "{}", provider.id());
        }
    }

    #[test]
    fn the_low_priority_discount_counts_only_when_the_call_went_through_a_batch() {
        crate::providers::install_fixtures();
        let request = TurnRequest {
            model: "mk-large-2".into(),
            system: String::new(),
            messages: Vec::new(),
            tools: Vec::new(),
            effort: domain::Effort::Medium,
            max_tokens: 100,
            intent: crate::model::Intent::LATER,
        };
        let cost_of = |batched: bool| {
            let meter = Metered { provider: ModelProvider::named("maker-sub"), ..metered(None) };
            let reply = ScriptedModel::reply(vec![Block::Text("ok".into())]).expect("reply");
            meter.record(&request, &Reply { batched, ..reply }).expect("recorded");
            meter.ledger.cost().expect("priced")
        };
        let (now, batched) = (cost_of(false), cost_of(true));
        assert!(now > 0.0);
        assert!((batched - now * 0.5).abs() < 1e-12, "{batched} vs {now}");
    }

    #[test]
    fn a_call_s_searches_and_the_tokens_of_a_modality_are_charged_by_their_own_prices() {
        crate::providers::install_testing();
        let way = llm_providers::testing::METERED_WAY;
        let audio = domain::billing::ModalityTokens { input: 400_000, ..Default::default() };
        let usage = |searches: u64, modality: &str| ModelUsage {
            model: "keyed-too:model-b".into(),
            input: 1_000_000,
            searches,
            way: domain::billing::UsageWay::of(way, None),
            modalities: Some(Box::new([(modality.to_owned(), audio)].into())),
            ..ModelUsage::default()
        };
        let cost = |searches, modality| {
            let usd = estimate("keyed-too", &usage(searches, modality), llm_providers::today()).expect("priced");
            (usd * 1000.0).round() as u64
        };
        assert_eq!(cost(0, "image"), 1_000, "a modality without prices is charged as text");
        assert_eq!(cost(0, "audio"), 600 + 1_200);
        assert_eq!(cost(3, "image"), 1_250, "a search charged per prompt counts once a call");
        let more = domain::billing::ModalityTokens { input: 9_000_000, ..Default::default() };
        let beyond =
            ModelUsage { modalities: Some(Box::new([("audio".to_owned(), more)].into())), ..usage(0, "audio") };
        let usd = estimate("keyed-too", &beyond, llm_providers::today()).expect("priced");
        assert!((usd - 3.0).abs() < 1e-9, "a modality never counts more than the call's own tokens: {usd}");
    }

    #[test]
    fn cache_writes_are_charged_by_the_lifetime_reported_and_the_rest_by_the_one_asked_for() {
        crate::providers::install_testing();
        let wrote = |split: &[(&str, u64)]| ModelUsage {
            model: "keyed-too:model-b".into(),
            cache_write: 1_000_000,
            way: domain::billing::UsageWay::of(llm_providers::testing::METERED_WAY, None),
            cache_writes: (!split.is_empty())
                .then(|| Box::new(split.iter().map(|(name, tokens)| ((*name).to_owned(), *tokens)).collect())),
            ..ModelUsage::default()
        };
        let cost = |cache, split: &[(&str, u64)]| {
            let usd = estimate_cached("keyed-too", &wrote(split), cache, llm_providers::today()).expect("priced");
            (usd * 1000.0).round() as u64
        };
        assert_eq!((cost(Cache::Short, &[]), cost(Cache::Long, &[])), (1_250, 2_000));
        assert_eq!(cost(Cache::Long, &[("short", 1_000_000)]), 1_250, "what was written decides, not what was asked");
        assert_eq!(cost(Cache::Short, &[("short", 400_000), ("long", 600_000)]), 500 + 1_200);
        assert_eq!(cost(Cache::Short, &[("long", 400_000)]), 800 + 750, "the rest keeps the price asked for");
        assert_eq!(cost(Cache::Short, &[("odd", 1_000_000)]), 1_250, "a lifetime without a price too");
        assert_eq!(cost(Cache::Short, &[("long", 9_000_000)]), 2_000, "never more than the call's own writes");
    }

    #[derive(Default)]
    struct Heard(Mutex<Vec<EngineEvent>>);

    impl EventSink for Heard {
        fn emit(&self, _run: domain::RunId, event: EngineEvent) {
            self.0.lock().expect("heard").push(event);
        }
    }

    #[test]
    fn a_call_is_charged_to_the_provider_model_way_and_rule_that_served_it() {
        crate::providers::install_testing();
        let heard = Arc::new(Heard::default());
        let meter = Metered {
            provider: ModelProvider::named("keyed"),
            gate: RunGate::new(domain::RunId::new(), heard.clone()),
            rule: Some("near".into()),
            ..metered(None)
        };
        let request = TurnRequest {
            model: "m".into(),
            system: String::new(),
            messages: Vec::new(),
            tools: Vec::new(),
            effort: domain::Effort::Medium,
            max_tokens: 100,
            intent: Default::default(),
        };
        let via = crate::model::Via {
            provider: "keyed-too".into(),
            model: "keyed-too:model-b".into(),
            rule: Some("far".into()),
            way: llm_providers::testing::METERED_WAY.into(),
        };
        let reply = ScriptedModel::reply(vec![Block::Text("ok".into())]).expect("reply");
        let usage = llm_providers::transcript::Usage { input: 1_000_000, output: 1_000_000, ..Default::default() };
        let handed = Reply { usage, via: Some(via), account: Some("b@x.io".into()), ..reply.clone() };
        meter.record(&request, &handed).expect("recorded");
        meter.record(&request, &reply).expect("recorded");
        let spent: Vec<ModelUsage> = heard
            .0
            .lock()
            .expect("heard")
            .iter()
            .filter_map(|event| match event {
                EngineEvent::Usage(usage) => Some(usage.clone()),
                _ => None,
            })
            .collect();
        let far = &spent[0];
        assert_eq!(
            (far.provider.as_str(), far.model.as_str(), far.account.as_str()),
            ("keyed-too", "keyed-too:model-b", "b@x.io")
        );
        assert_eq!((far.rule.as_deref(), far.way_name()), (Some("far"), Some("Keyed Too API")));
        assert_eq!(
            (far.estimated_cost_usd, far.price_date.as_str()),
            (Some(3.0), "2026-11-29"),
            "the way's own prices"
        );
        assert_eq!((spent[1].provider.as_str(), spent[1].rule.as_deref()), ("keyed", Some("near")));
        assert_eq!(spent[1].way_name(), None);
    }
}
