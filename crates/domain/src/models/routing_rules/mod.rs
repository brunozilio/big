mod check;
mod fields;
mod legacy;
mod resolve;
mod said;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use check::{Invalid, Known, validate};
pub use fields::{FieldSpec, FixedValue, Said, ValuesFrom, read_fields};
pub use legacy::upgraded;
pub use resolve::{Check, Turn, resolve};
pub use said::{refusal, skip_said};

pub const ROLE: &str = "role";
pub const POOL: &str = "pool";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Spread {
    #[default]
    Order,
    Rotate,
    Headroom,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    pub field: String,
    #[serde(default)]
    pub values: Vec<String>,
}

impl Condition {
    pub fn new(field: &str, values: &[&str]) -> Self {
        Self { field: field.to_owned(), values: values.iter().map(|value| (*value).to_owned()).collect() }
    }

    fn holds(&self, facts: &Facts) -> bool {
        facts.of(&self.field).iter().any(|seen| self.values.contains(seen))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiRule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub when: Vec<Condition>,
    #[serde(default, rename = "use")]
    pub uses: Vec<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub spread: Spread,
}

impl AiRule {
    pub fn matches(&self, facts: &Facts) -> bool {
        self.when.iter().all(|condition| condition.holds(facts))
    }

    pub fn conditions_on(&self, field: &str) -> bool {
        self.when.iter().any(|condition| condition.field == field)
    }

    pub fn shown(&self) -> String {
        if self.name.trim().is_empty() { self.id.clone() } else { self.name.clone() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pool {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub accounts: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSetting {
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default)]
    pub usage_cap: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingBook {
    #[serde(default)]
    pub rules: Vec<AiRule>,
    #[serde(default)]
    pub pools: Vec<Pool>,
    #[serde(default)]
    pub accounts: Vec<AccountSetting>,
}

impl RoutingBook {
    pub fn cap(&self, reference: &str) -> Option<u32> {
        self.accounts.iter().find(|setting| setting.reference == reference).and_then(|setting| setting.usage_cap)
    }

    pub fn expand(&self, uses: &[String]) -> Vec<String> {
        let mut accounts: Vec<String> = Vec::new();
        for entry in uses {
            let named = pool_id(entry).and_then(|id| self.pools.iter().find(|pool| pool.id == id));
            let more = named.map_or_else(|| vec![entry.clone()], |pool| pool.accounts.clone());
            for account in more {
                if !accounts.contains(&account) {
                    accounts.push(account);
                }
            }
        }
        accounts
    }

    pub fn wants_fresh_usage(&self, near: f64, used: &dyn Fn(&str) -> Option<f64>) -> bool {
        self.accounts.iter().any(|setting| {
            let cap = setting.usage_cap.map(f64::from);
            cap.zip(used(&setting.reference)).is_some_and(|(cap, used)| used >= cap - near)
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Run<'a> {
    pub owner: Option<&'a str>,
    pub item: Option<&'a str>,
    pub role: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub agent: Option<&'a str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts(BTreeMap<String, Vec<String>>);

impl Facts {
    pub fn of(&self, field: &str) -> &[String] {
        self.0.get(field).map_or(&[], Vec::as_slice)
    }

    pub fn set(&mut self, field: &str, values: Vec<String>) {
        let values: Vec<String> = values.into_iter().filter(|value| !value.is_empty()).collect();
        if values.is_empty() {
            self.0.remove(field);
        } else {
            self.0.insert(field.to_owned(), values);
        }
    }

    #[must_use]
    pub fn with(mut self, field: &str, values: &[&str]) -> Self {
        self.set(field, values.iter().map(|value| (*value).to_owned()).collect());
        self
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Standing {
    pub missing: bool,
    pub elsewhere: bool,
    pub blocked: bool,
    pub unmet: bool,
    pub lapsed: bool,
    pub used: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Skip {
    Missing,
    Elsewhere,
    Blocked,
    Unmet,
    Lapsed,
    Capped { used: f64, cap: u32 },
}

impl Standing {
    pub fn skip(&self, cap: Option<u32>) -> Option<Skip> {
        let capped = cap
            .zip(self.used)
            .filter(|(cap, used)| *used >= f64::from(*cap))
            .map(|(cap, used)| Skip::Capped { used, cap });
        let flags = [
            (self.missing, Skip::Missing),
            (self.elsewhere, Skip::Elsewhere),
            (self.blocked, Skip::Blocked),
            (self.unmet, Skip::Unmet),
            (self.lapsed, Skip::Lapsed),
        ];
        flags.into_iter().find(|(set, _)| *set).map(|(_, skip)| skip).or(capped)
    }

    pub fn headroom(&self, cap: Option<u32>) -> f64 {
        self.used.map_or(100.0, |used| cap.map_or(100.0, f64::from) - used)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Skipped {
    pub account: String,
    pub rule: String,
    pub skip: Skip,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Routing {
    pub matched: Vec<String>,
    pub rule: Option<String>,
    pub model: Option<String>,
    pub accounts: Vec<String>,
    pub skipped: Vec<Skipped>,
    pub rotated: Vec<String>,
}

impl Routing {
    pub fn refused(&self) -> bool {
        self.accounts.is_empty()
    }
}

pub fn account_ref(provider: &str, account: &str) -> String {
    format!("{provider}:{account}")
}

pub fn split_ref(reference: &str) -> Option<(&str, &str)> {
    reference.split_once(':').filter(|(provider, _)| !provider.is_empty() && *provider != POOL)
}

pub fn pool_ref(id: &str) -> String {
    format!("{POOL}:{id}")
}

pub fn pool_id(entry: &str) -> Option<&str> {
    entry.strip_prefix(POOL).and_then(|rest| rest.strip_prefix(':'))
}

#[cfg(test)]
mod tests;
