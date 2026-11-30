use std::collections::BTreeMap;

use domain::billing::TokenRates;
use serde::{Deserialize, Deserializer};

use crate::model::intent::Cache;

const TABLE: &str = "prices_";
const MICRO: f64 = 1_000_000.0;
const SHORT: &str = "short";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum CacheWrite {
    Every(f64),
    Lifetimes(BTreeMap<String, f64>),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: CacheWrite,
    #[serde(default)]
    pub modalities: BTreeMap<String, ModalityRates>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModalityRates {
    #[serde(default)]
    pub input: Option<f64>,
    #[serde(default)]
    pub output: Option<f64>,
    #[serde(default)]
    pub cache_read: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchUnit {
    #[default]
    Query,
    Prompt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchPrice {
    pub micro: u64,
    pub per: SearchUnit,
}

impl SearchPrice {
    pub fn cost(self, searches: u64) -> f64 {
        let units = match self.per {
            SearchUnit::Query => searches,
            SearchUnit::Prompt => searches.min(1),
        };
        domain::billing::searches_cost(self.micro, units)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Tier {
    pub above: u64,
    #[serde(flatten)]
    pub rates: Rates,
}

pub type Day = jiff::civil::Date;

pub fn today() -> Day {
    jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC).date()
}

pub fn day_at(ms: u64) -> Day {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_else(today, |at| at.to_zoned(jiff::tz::TimeZone::UTC).date())
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Price {
    #[serde(flatten)]
    pub rates: Rates,
    #[serde(default)]
    pub tiers: Vec<Tier>,
    #[serde(default)]
    pub later_discount: Option<f64>,
    #[serde(default)]
    pub search: Option<f64>,
    #[serde(default)]
    pub search_per: SearchUnit,
    #[serde(default, deserialize_with = "effective")]
    pub from: Option<Day>,
}

fn effective<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Day>, D::Error> {
    let given = Option::<String>::deserialize(deserializer)?;
    match given.as_deref().map(str::trim).filter(|day| !day.is_empty()) {
        None => Ok(None),
        Some(day) => day.parse::<Day>().map(Some).map_err(serde::de::Error::custom),
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
enum Listed {
    Dated(Vec<Price>),
    One(Box<Price>),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prices(Vec<(String, Vec<Price>)>);

pub static NONE: Prices = Prices(Vec::new());

impl<'de> Deserialize<'de> for Prices {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let listed = BTreeMap::<String, Listed>::deserialize(deserializer)?;
        let dated = |listed| match listed {
            Listed::Dated(prices) => prices,
            Listed::One(price) => vec![*price],
        };
        Ok(Prices(listed.into_iter().map(|(name, listed)| (key(&name), dated(listed))).collect()))
    }
}

impl Prices {
    pub fn price(&self, model: &str, on: Day) -> Option<&Price> {
        let wanted = key(model);
        let (_, prices) = self.0.iter().find(|(known, _)| *known == wanted)?;
        prices.iter().filter(|price| price.from.is_none_or(|from| from <= on)).max_by_key(|price| price.from)
    }

    pub fn rates(&self, model: &str, prompt_tokens: u64, cache: Cache, on: Day) -> Option<TokenRates> {
        self.price(model, on).map(|price| price.rates(prompt_tokens, cache))
    }

    pub fn search(&self, model: &str, on: Day) -> Option<SearchPrice> {
        let price = self.price(model, on)?;
        let usd = price.search.filter(|usd| *usd >= 0.0)?;
        Some(SearchPrice { micro: micro(usd), per: price.search_per })
    }

    pub fn cache_write(&self, model: &str, lifetime: &str, prompt_tokens: u64, on: Day) -> Option<u64> {
        match &self.price(model, on)?.due(prompt_tokens).cache_write {
            CacheWrite::Every(_) => None,
            CacheWrite::Lifetimes(by) => by.get(lifetime).copied().map(micro),
        }
    }

    pub fn modality(
        &self,
        model: &str,
        modality: &str,
        (prompt_tokens, cache): (u64, Cache),
        on: Day,
    ) -> Option<TokenRates> {
        let rates = self.price(model, on)?.due(prompt_tokens);
        let own = rates.modalities.iter().find(|(name, _)| name.trim().eq_ignore_ascii_case(modality))?.1;
        let text = rates.micro(cache);
        Some(TokenRates {
            input: own.input.map_or(text.input, micro),
            output: own.output.map_or(text.output, micro),
            cache_read: own.cache_read.map_or(text.cache_read, micro),
            cache_write: text.cache_write,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Price {
    pub fn rates(&self, prompt_tokens: u64, cache: Cache) -> TokenRates {
        self.due(prompt_tokens).micro(cache)
    }

    fn due(&self, prompt_tokens: u64) -> &Rates {
        let chosen = self.tiers.iter().filter(|tier| prompt_tokens > tier.above).map(|tier| &tier.rates).next_back();
        chosen.unwrap_or(&self.rates)
    }
}

impl Rates {
    fn micro(&self, cache: Cache) -> TokenRates {
        let write = match &self.cache_write {
            CacheWrite::Every(usd) => *usd,
            CacheWrite::Lifetimes(by) => by
                .get(cache.lifetime())
                .or_else(|| by.get(SHORT))
                .or_else(|| by.values().next())
                .copied()
                .unwrap_or(0.0),
        };
        TokenRates {
            input: micro(self.input),
            output: micro(self.output),
            cache_read: micro(self.cache_read),
            cache_write: micro(write),
        }
    }
}

fn micro(usd: f64) -> u64 {
    (usd * MICRO).round() as u64
}

pub fn overridden(provider: &str, model: &str, prompt_tokens: u64) -> Option<TokenRates> {
    let table = brand::section(&format!("{TABLE}{}", key(provider)));
    let line = lookup(table, model)?;
    tier(line, prompt_tokens)
}

fn lookup(pairs: &'static [(&'static str, &'static str)], name: &str) -> Option<&'static str> {
    let wanted = key(name);
    pairs.iter().find(|(key, _)| *key == wanted).map(|(_, value)| *value)
}

fn key(name: &str) -> String {
    let bare = name.rsplit(':').next().unwrap_or(name);
    bare.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

fn tier(line: &str, prompt_tokens: u64) -> Option<TokenRates> {
    let mut chosen = None;
    for (at, part) in line.split('|').enumerate() {
        let mut words = part.split_whitespace();
        let above = if at == 0 { 0 } else { words.next()?.parse::<u64>().ok()? };
        let rates = rates(words)?;
        if prompt_tokens > above || at == 0 {
            chosen = Some(rates);
        }
    }
    chosen
}

fn rates<'a>(words: impl Iterator<Item = &'a str>) -> Option<TokenRates> {
    let amounts: Vec<u64> = words.map(|word| word.parse::<f64>().ok().map(micro)).collect::<Option<_>>()?;
    match amounts[..] {
        [input, output, cache_read, cache_write] => Some(TokenRates { input, output, cache_read, cache_write }),
        _ => None,
    }
}

#[cfg(test)]
#[path = "prices_tests.rs"]
mod tests;
