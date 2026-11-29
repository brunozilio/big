mod check;
mod said;

use serde::{Deserialize, Serialize};

pub use check::{Invalid, Known, validate};
pub use said::{refusal, skip_said};

pub const DEFAULT_CAP: u32 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubjectKind {
    Person,
    Team,
    Org,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    pub kind: SubjectKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl Subject {
    pub fn org() -> Self {
        Self { kind: SubjectKind::Org, id: None }
    }

    pub fn person(id: &str) -> Self {
        Self { kind: SubjectKind::Person, id: Some(id.to_owned()) }
    }

    pub fn team(id: &str) -> Self {
        Self { kind: SubjectKind::Team, id: Some(id.to_owned()) }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Spread {
    #[default]
    Order,
    Rotate,
}

fn default_cap() -> u32 {
    DEFAULT_CAP
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiRule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub subjects: Vec<Subject>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub accounts: Vec<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub spread: Spread,
    #[serde(default = "default_cap")]
    pub usage_cap: u32,
    #[serde(default)]
    pub falls_back: bool,
}

impl AiRule {
    fn serves(&self, role: Option<&str>) -> bool {
        match (&self.role, role) {
            (None, _) => true,
            (Some(own), Some(asked)) => own.eq_ignore_ascii_case(asked.trim()),
            (Some(_), None) => false,
        }
    }

    fn level(&self, who: &Who) -> Option<u8> {
        self.subjects
            .iter()
            .filter_map(|subject| match subject.kind {
                SubjectKind::Person => {
                    (who.person.is_some() && subject.id.as_deref() == who.person.as_deref()).then_some(0)
                }
                SubjectKind::Team => {
                    subject.id.as_ref().is_some_and(|team| who.teams.iter().any(|own| own == team)).then_some(1)
                }
                SubjectKind::Org => Some(2),
            })
            .min()
    }

    pub fn is_org(&self) -> bool {
        self.subjects.iter().any(|subject| subject.kind == SubjectKind::Org)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    pub person: Option<String>,
    pub teams: Vec<String>,
}

pub fn winner<'a>(rules: &'a [AiRule], who: &Who, role: Option<&str>) -> Option<&'a AiRule> {
    rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.serves(role))
        .filter_map(|(at, rule)| rule.level(who).map(|level| ((level, at), rule)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, rule)| rule)
}

pub fn org_rule<'a>(rules: &'a [AiRule], role: Option<&str>) -> Option<&'a AiRule> {
    winner(rules, &Who::default(), role)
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
    pub fn skip(&self, cap: u32) -> Option<Skip> {
        let capped = self.used.filter(|used| *used >= f64::from(cap)).map(|used| Skip::Capped { used, cap });
        let flags = [
            (self.missing, Skip::Missing),
            (self.elsewhere, Skip::Elsewhere),
            (self.blocked, Skip::Blocked),
            (self.unmet, Skip::Unmet),
            (self.lapsed, Skip::Lapsed),
        ];
        flags.into_iter().find(|(set, _)| *set).map(|(_, skip)| skip).or(capped)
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
    pub winner: String,
    pub rule: Option<String>,
    pub rule_name: String,
    pub model: Option<String>,
    pub accounts: Vec<String>,
    pub skipped: Vec<Skipped>,
}

impl Routing {
    pub fn refused(&self) -> bool {
        self.accounts.is_empty()
    }
}

pub type Check<'a> = dyn Fn(Option<&str>, &str) -> Standing + 'a;

fn usable(rule: &AiRule, model: Option<&str>, check: &Check<'_>, skipped: &mut Vec<Skipped>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for account in &rule.accounts {
        if kept.contains(account) {
            continue;
        }
        match check(model, account).skip(rule.usage_cap) {
            Some(skip) => skipped.push(Skipped { account: account.clone(), rule: rule.id.clone(), skip }),
            None => kept.push(account.clone()),
        }
    }
    kept
}

fn spread(mut accounts: Vec<String>, rule: &AiRule, turn: u64) -> Vec<String> {
    if rule.spread == Spread::Rotate && !accounts.is_empty() {
        let len = u64::try_from(accounts.len()).unwrap_or(1);
        let start = usize::try_from(turn % len).unwrap_or(0);
        accounts.rotate_left(start);
    }
    accounts
}

fn adopt(routing: &mut Routing, rule: &AiRule) {
    routing.rule = Some(rule.id.clone());
    routing.rule_name.clone_from(&rule.name);
    routing.model.clone_from(&rule.model);
}

pub fn resolve(rules: &[AiRule], who: &Who, role: Option<&str>, check: &Check<'_>, turn: u64) -> Option<Routing> {
    let chosen = winner(rules, who, role)?;
    let mut skipped = Vec::new();
    let mut routing = Routing { winner: chosen.id.clone(), rule_name: chosen.name.clone(), ..Routing::default() };
    let own = spread(usable(chosen, chosen.model.as_deref(), check, &mut skipped), chosen, turn);
    if !own.is_empty() {
        adopt(&mut routing, chosen);
        routing.accounts = own;
    }
    let backup = org_rule(rules, role).filter(|org| chosen.falls_back && org.id != chosen.id);
    if let Some(org) = backup {
        let model = if routing.accounts.is_empty() { org.model.as_deref() } else { chosen.model.as_deref() };
        let more = spread(usable(org, model, check, &mut skipped), org, turn);
        if routing.accounts.is_empty() && !more.is_empty() {
            adopt(&mut routing, org);
        }
        for account in more {
            if !routing.accounts.contains(&account) {
                routing.accounts.push(account);
            }
        }
    }
    routing.skipped = skipped;
    Some(routing)
}

pub fn account_ref(provider: &str, account: &str) -> String {
    format!("{provider}:{account}")
}

pub fn split_ref(reference: &str) -> Option<(&str, &str)> {
    reference.split_once(':').filter(|(provider, _)| !provider.is_empty())
}

#[cfg(test)]
mod tests;
