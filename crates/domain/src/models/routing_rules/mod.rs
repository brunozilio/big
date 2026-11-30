mod check;
mod fields;
mod legacy;
mod resolve;
mod said;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use check::{Invalid, Known, validate};
pub use fields::{Choice, FieldSpec, FixedValue, Said, ValuesFrom, at, choices, facts_of, read_fields, reading};
pub use legacy::{Upgrade, upgraded};
pub use resolve::{Check, Turn, resolve};
pub use said::{refusal, skip_said, spread_said};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Spread {
    #[default]
    Order,
    Rotate,
    Headroom,
}

impl Spread {
    pub const ALL: [Self; 3] = [Self::Order, Self::Rotate, Self::Headroom];

    pub fn key(self) -> &'static str {
        match self {
            Self::Order => "order",
            Self::Rotate => "rotate",
            Self::Headroom => "headroom",
        }
    }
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "RawUse")]
pub enum Use {
    Account(String),
    Pool(String),
}

impl Use {
    pub fn account(id: &str) -> Self {
        Self::Account(id.to_owned())
    }

    pub fn pool(id: &str) -> Self {
        Self::Pool(id.to_owned())
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawUse {
    Account { account: String },
    Pool { pool: String },
    Former(String),
}

impl From<RawUse> for Use {
    fn from(raw: RawUse) -> Self {
        match raw {
            RawUse::Account { account } => Self::Account(account),
            RawUse::Pool { pool } => Self::Pool(pool),
            RawUse::Former(text) => legacy::former_use(&text),
        }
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
    pub uses: Vec<Use>,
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
    #[serde(alias = "ref")]
    pub account: String,
    #[serde(default)]
    pub usage_cap: Option<u32>,
    #[serde(default)]
    pub window: Option<String>,
}

impl AccountSetting {
    pub fn capped(account: &str, cap: Option<u32>) -> Self {
        Self { account: account.to_owned(), usage_cap: cap, window: None }
    }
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
    pub fn setting(&self, account: &str) -> Option<&AccountSetting> {
        self.accounts.iter().find(|setting| setting.account == account)
    }

    pub fn cap(&self, account: &str) -> Option<u32> {
        self.setting(account).and_then(|setting| setting.usage_cap)
    }

    pub fn window(&self, account: &str) -> Option<&str> {
        self.setting(account).and_then(|setting| setting.window.as_deref())
    }

    pub fn expand(&self, uses: &[Use]) -> Vec<String> {
        let mut accounts: Vec<String> = Vec::new();
        for entry in uses {
            let more = match entry {
                Use::Account(id) => vec![id.clone()],
                Use::Pool(id) => {
                    self.pools.iter().find(|pool| pool.id == *id).map(|pool| pool.accounts.clone()).unwrap_or_default()
                }
            };
            for account in more {
                if !accounts.contains(&account) {
                    accounts.push(account);
                }
            }
        }
        accounts
    }

    pub fn wants_fresh_usage(&self, near: f64, used: &dyn Fn(&str, Option<&str>) -> Option<f64>) -> bool {
        self.accounts.iter().any(|setting| {
            let cap = setting.usage_cap.map(f64::from);
            cap.zip(used(&setting.account, setting.window.as_deref())).is_some_and(|(cap, used)| used >= cap - near)
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Run<'a> {
    pub owner: Option<&'a str>,
    pub item: Option<&'a str>,
    pub role: Option<&'a str>,
    pub purpose: Option<&'a str>,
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
        let mut kept: Vec<String> = Vec::new();
        for value in values {
            if !value.is_empty() && !kept.contains(&value) {
                kept.push(value);
            }
        }
        if kept.is_empty() {
            self.0.remove(field);
        } else {
            self.0.insert(field.to_owned(), kept);
        }
    }

    #[must_use]
    pub fn with(mut self, field: &str, values: &[&str]) -> Self {
        self.set(field, values.iter().map(|value| (*value).to_owned()).collect());
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Window {
    pub id: String,
    pub label: String,
    pub used: f64,
}

impl Window {
    pub fn new(id: &str, label: &str, used: f64) -> Self {
        Self { id: id.to_owned(), label: label.to_owned(), used }
    }
}

pub fn used_in(windows: &[Window], chosen: Option<&str>) -> Option<f64> {
    let picked = chosen.and_then(|id| windows.iter().find(|window| window.id == id)).map(|window| window.used);
    picked.or_else(|| windows.iter().map(|window| window.used).reduce(f64::max))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Standing {
    pub missing: bool,
    pub elsewhere: bool,
    pub blocked: bool,
    pub unmet: bool,
    pub lapsed: bool,
    pub windows: Vec<Window>,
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
    pub fn used(&self, window: Option<&str>) -> Option<f64> {
        used_in(&self.windows, window)
    }

    pub fn skip(&self, cap: Option<u32>, window: Option<&str>) -> Option<Skip> {
        let capped = cap
            .zip(self.used(window))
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

    pub fn headroom(&self, cap: Option<u32>, window: Option<&str>) -> f64 {
        self.used(window).map_or(100.0, |used| cap.map_or(100.0, f64::from) - used)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Skipped {
    pub account: String,
    pub rule: String,
    pub skip: Skip,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pick {
    pub account: String,
    pub rule: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Routing {
    pub matched: Vec<String>,
    pub rule: Option<String>,
    pub model: Option<String>,
    pub accounts: Vec<String>,
    pub picks: Vec<Pick>,
    pub skipped: Vec<Skipped>,
    pub rotated: Vec<String>,
}

impl Routing {
    pub fn refused(&self) -> bool {
        self.accounts.is_empty()
    }
}

#[cfg(test)]
mod tests;
