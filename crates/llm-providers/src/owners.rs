use domain::ModelOption;
use domain::billing::TokenRates;

use crate::Provider;
use crate::model::Cache;
use crate::prices::{Day, Prices, SearchPrice, SearchUnit};

pub fn owns<P: Provider + ?Sized>(provider: &P, model: &str) -> bool {
    let model = bare(model).to_ascii_lowercase();
    provider.owns().iter().any(|prefix| model.starts_with(&prefix.to_ascii_lowercase()))
}

pub fn owner(model: &str) -> Option<&'static dyn Provider> {
    crate::providers::all().into_iter().find(|provider| owns(*provider, model))
}

pub fn serves<P: Provider + ?Sized>(provider: &P, model: &str) -> bool {
    if provider.owns().is_empty() { owner(model).is_some() } else { owns(provider, model) }
}

pub fn maker(model: &str) -> Option<&'static str> {
    let id = model.to_ascii_lowercase();
    let words: Vec<&str> = id.split(|letter: char| !letter.is_ascii_alphanumeric()).collect();
    let providers = crate::providers::all();
    let mut makers = providers.iter().flat_map(|provider| provider.makers().iter());
    makers
        .find(|(word, _)| words.iter().any(|said| said.starts_with(&word.to_ascii_lowercase())))
        .map(|(_, logo)| *logo)
}

pub fn logo(model: &str, served: domain::ModelProvider) -> &'static str {
    maker(model).or_else(|| crate::providers::find(served).map(|provider| provider.logo())).unwrap_or_default()
}

#[derive(Debug, Clone, Copy)]
pub struct Asked {
    pub prompt_tokens: u64,
    pub cache: Cache,
    pub on: Day,
}

impl Asked {
    pub fn today(prompt_tokens: u64, cache: Cache) -> Self {
        Self { prompt_tokens, cache, on: crate::prices::today() }
    }
}

pub fn priced(provider: &dyn Provider, model: &str, asked: Asked) -> Option<TokenRates> {
    let named = provider.price_name(model);
    crate::prices::overridden(provider.id(), &named, asked.prompt_tokens)
        .or_else(|| provider.prices().rates(&named, asked.prompt_tokens, asked.cache, asked.on))
}

fn way_table<'a>(provider: &'a dyn Provider, way: &str) -> Option<&'a crate::prices::Prices> {
    crate::ways::billing(provider, way).map(|billing| &billing.prices).filter(|prices| !prices.is_empty())
}

pub fn priced_way(provider: &dyn Provider, way: &str, model: &str, asked: Asked) -> Option<TokenRates> {
    match way_table(provider, way) {
        Some(prices) => crate::prices::overridden(&format!("{}_{}", provider.id(), way.trim()), model, asked.prompt_tokens)
            .or_else(|| prices.rates(model, asked.prompt_tokens, asked.cache, asked.on)),
        None => priced(provider, model, asked),
    }
}

fn table_of<'a>(
    provider: &'a dyn Provider,
    way: &str,
    model: &str,
    prompt_tokens: u64,
) -> Option<(&'a Prices, String)> {
    let (section, prices, named) = match way_table(provider, way) {
        Some(prices) => (format!("{}_{}", provider.id(), way.trim()), prices, model.to_owned()),
        None => (provider.id().to_owned(), provider.prices(), provider.price_name(model)),
    };
    let overridden = crate::prices::overridden(&section, &named, prompt_tokens).is_some();
    (!overridden).then_some((prices, named))
}

pub fn priced_modality(
    provider: &dyn Provider,
    way: &str,
    (model, modality): (&str, &str),
    asked: Asked,
) -> Option<TokenRates> {
    let (prices, named) = table_of(provider, way, model, asked.prompt_tokens)?;
    prices.modality(&named, modality, (asked.prompt_tokens, asked.cache), asked.on)
}

pub fn priced_cache_write(
    provider: &dyn Provider,
    way: &str,
    (model, lifetime): (&str, &str),
    asked: Asked,
) -> Option<u64> {
    let (prices, named) = table_of(provider, way, model, asked.prompt_tokens)?;
    prices.cache_write(&named, lifetime, asked.prompt_tokens, asked.on)
}

pub fn search_price(provider: &dyn Provider, way: &str, model: &str, on: Day) -> Option<SearchPrice> {
    let declared = match way_table(provider, way) {
        Some(prices) => prices.search(model, on),
        None => provider.prices().search(&provider.price_name(model), on),
    };
    declared.or_else(|| provider.search_price().map(|micro| SearchPrice { micro, per: SearchUnit::Query }))
}

pub fn price_date(provider: &dyn Provider, way: &str) -> String {
    let own = crate::ways::billing(provider, way).map(|billing| billing.price_date.trim()).filter(|date| !date.is_empty());
    own.unwrap_or_else(|| provider.price_date()).to_owned()
}

pub fn later_discount(provider: &dyn Provider, model: &str, on: Day) -> Option<f64> {
    let declared = provider.prices().price(&provider.price_name(model), on).and_then(|price| price.later_discount);
    declared.or_else(|| provider.later_discount()).filter(|discount| (0.0..=1.0).contains(discount))
}

pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

pub fn efforts(model: &ModelOption) -> Vec<&'static str> {
    let Some(caps) = model.capabilities.as_ref() else { return Vec::new() };
    if !caps.reasoning_levels.is_empty() {
        return EFFORTS.into_iter().filter(|level| caps.reasoning_levels.iter().any(|given| given == level)).collect();
    }
    if caps.reasoning { EFFORTS.to_vec() } else { Vec::new() }
}

fn bare(model: &str) -> &str {
    model.rsplit(':').next().unwrap_or(model)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_efforts_offered_are_what_the_catalog_declares() {
        use domain::ModelOption;
        use domain::model::ModelCapabilities;
        let with = |caps: Option<ModelCapabilities>| {
            let mut model = ModelOption::new("x:acme-opus-5-5", "x");
            model.capabilities = caps;
            crate::efforts(&model)
        };
        assert!(with(None).is_empty(), "no vendor is guessed from the model's name");
        let levels = ModelCapabilities { reasoning_levels: vec!["high".into(), "low".into()], ..Default::default() };
        assert_eq!(with(Some(levels)), ["low", "high"]);
        assert_eq!(with(Some(ModelCapabilities { reasoning: true, ..Default::default() })), crate::EFFORTS);
        assert!(with(Some(ModelCapabilities::default())).is_empty());
    }
}
