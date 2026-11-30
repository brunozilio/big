use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{AccountSetting, AiRule, Condition, Pool, RoutingBook, Spread, Use};

const OLD_CAP: u32 = 90;
const OLD_POOL: &str = "pool:";
const PERSON: &str = "person";
const FORMER_GROUP_KIND: &str = "team";
const GROUP: &str = "group";
const ROLE: &str = "role";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upgrade {
    pub person: String,
    pub group: String,
    pub role: String,
    pub former: Vec<(String, String)>,
}

impl Default for Upgrade {
    fn default() -> Self {
        Self { person: PERSON.to_owned(), group: GROUP.to_owned(), role: ROLE.to_owned(), former: Vec::new() }
    }
}

impl Upgrade {
    fn account(&self, id: &str) -> String {
        self.former.iter().find(|(old, _)| old == id).map_or_else(|| id.to_owned(), |(_, new)| new.clone())
    }
}

pub(super) fn former_use(text: &str) -> Use {
    match text.strip_prefix(OLD_POOL) {
        Some(pool) => Use::Pool(pool.to_owned()),
        None => Use::Account(text.to_owned()),
    }
}

fn old_cap() -> u32 {
    OLD_CAP
}

#[derive(Deserialize)]
struct OldSubject {
    kind: String,
    #[serde(default)]
    id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldRule {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    subjects: Vec<OldSubject>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    accounts: Vec<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    spread: Spread,
    #[serde(default = "old_cap")]
    usage_cap: u32,
}

fn is_old(row: &Value) -> bool {
    row.get("use").is_none()
        && ["subjects", "accounts", "usageCap", "fallsBack"].iter().any(|key| row.get(key).is_some())
}

fn ids_of(old: &OldRule, kind: &str) -> Vec<String> {
    old.subjects.iter().filter(|subject| subject.kind == kind).filter_map(|subject| subject.id.clone()).collect()
}

fn split(old: OldRule, upgrade: &Upgrade) -> Vec<(u8, AiRule)> {
    let mut role: Vec<Condition> = Vec::new();
    if let Some(named) = old.role.as_deref().map(str::trim).filter(|named| !named.is_empty()) {
        role.push(Condition::new(&upgrade.role, &[named]));
    }
    let base = AiRule {
        id: old.id.clone(),
        name: old.name.clone(),
        when: role.clone(),
        uses: old.accounts.iter().map(|text| former_use(text)).collect(),
        model: old.model.clone(),
        spread: old.spread,
    };
    if old.subjects.iter().any(|subject| subject.kind == "org") {
        return vec![(2, base)];
    }
    let (people, groups) = (ids_of(&old, PERSON), ids_of(&old, FORMER_GROUP_KIND));
    let mut parts: Vec<(u8, AiRule)> = Vec::new();
    for (level, kind, field, values) in [(0, PERSON, &upgrade.person, people), (1, GROUP, &upgrade.group, groups)] {
        if values.is_empty() {
            continue;
        }
        let mut rule = base.clone();
        if !parts.is_empty() {
            rule.id = format!("{}-{kind}", old.id);
        }
        rule.when.insert(0, Condition { field: field.clone(), values });
        parts.push((level, rule));
    }
    if parts.is_empty() { vec![(2, base)] } else { parts }
}

fn lower_cap(accounts: &mut Vec<AccountSetting>, account: &str, cap: u32) {
    match accounts.iter_mut().find(|setting| setting.account == account) {
        Some(setting) => setting.usage_cap = Some(setting.usage_cap.map_or(cap, |own| own.min(cap))),
        None => accounts.push(AccountSetting::capped(account, Some(cap))),
    }
}

fn rules_of(
    rows: Vec<Value>,
    accounts: &mut Vec<AccountSetting>,
    upgrade: &Upgrade,
) -> serde_json::Result<Vec<AiRule>> {
    if !rows.iter().any(is_old) {
        return rows.into_iter().map(serde_json::from_value).collect();
    }
    let mut ranked: Vec<(u8, AiRule)> = Vec::new();
    for row in rows {
        if !is_old(&row) {
            ranked.push((2, serde_json::from_value(row)?));
            continue;
        }
        let old: OldRule = serde_json::from_value(row)?;
        for account in &old.accounts {
            lower_cap(accounts, account, old.usage_cap);
        }
        ranked.extend(split(old, upgrade));
    }
    ranked.sort_by_key(|(level, _)| *level);
    Ok(ranked.into_iter().map(|(_, rule)| rule).collect())
}

fn renamed(book: &mut RoutingBook, upgrade: &Upgrade) {
    for rule in &mut book.rules {
        for entry in &mut rule.uses {
            if let Use::Account(id) = entry {
                *id = upgrade.account(id);
            }
        }
    }
    for pool in &mut book.pools {
        pool.accounts = pool.accounts.iter().map(|id| upgrade.account(id)).collect();
    }
    let mut kept: Vec<AccountSetting> = Vec::new();
    for mut setting in std::mem::take(&mut book.accounts) {
        setting.account = upgrade.account(&setting.account);
        if !kept.iter().any(|known| known.account == setting.account) {
            kept.push(setting);
        }
    }
    book.accounts = kept;
}

fn read<T: DeserializeOwned>(rows: &[Value]) -> serde_json::Result<Vec<T>> {
    rows.iter().cloned().map(serde_json::from_value).collect()
}

fn differs<T: serde::Serialize>(kept: &[T], raw: &[Value]) -> serde_json::Result<bool> {
    let now: Vec<Value> = kept.iter().map(serde_json::to_value).collect::<serde_json::Result<_>>()?;
    Ok(now != raw)
}

pub fn upgraded(
    rules: Vec<Value>,
    pools: Vec<Value>,
    accounts: Vec<Value>,
    upgrade: &Upgrade,
) -> serde_json::Result<(RoutingBook, bool)> {
    let raw = (rules.clone(), pools.clone(), accounts.clone());
    let mut settings: Vec<AccountSetting> = read(&accounts)?;
    let rules = rules_of(rules, &mut settings, upgrade)?;
    let pools: Vec<Pool> = read(&pools)?;
    let mut book = RoutingBook { rules, pools, accounts: settings };
    renamed(&mut book, upgrade);
    let changed = differs(&book.rules, &raw.0)? || differs(&book.pools, &raw.1)? || differs(&book.accounts, &raw.2)?;
    Ok((book, changed))
}
