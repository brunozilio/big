use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{AiRule, Condition, Pool, RoutingBook, Spread, Target, Use};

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
        Some(pool) => Use::pool(pool),
        None => Use::account(text),
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountSetting {
    #[serde(alias = "ref")]
    account: String,
    #[serde(default)]
    usage_cap: Option<u32>,
    #[serde(default)]
    window: Option<String>,
}

impl AccountSetting {
    fn limits(&self) -> bool {
        self.usage_cap.is_some() || self.window.is_some()
    }

    fn onto(&self, entry: Use) -> Use {
        entry.limited(self.usage_cap, self.window.as_deref())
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
        None => accounts.push(AccountSetting { account: account.to_owned(), usage_cap: Some(cap), window: None }),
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

fn renamed(book: &mut RoutingBook, settings: Vec<AccountSetting>, upgrade: &Upgrade) -> Vec<AccountSetting> {
    for rule in &mut book.rules {
        for entry in &mut rule.uses {
            if let Target::Account(id) = &mut entry.target {
                *id = upgrade.account(id);
            }
        }
    }
    for pool in &mut book.pools {
        pool.accounts = pool.accounts.iter().map(|id| upgrade.account(id)).collect();
    }
    let mut kept: Vec<AccountSetting> = Vec::new();
    for mut setting in settings {
        setting.account = upgrade.account(&setting.account);
        if !kept.iter().any(|known| known.account == setting.account) {
            kept.push(setting);
        }
    }
    kept
}

fn limited(entry: Use, pools: &[Pool], settings: &[AccountSetting]) -> Vec<Use> {
    let of = |id: &str| settings.iter().find(|setting| setting.account == id && setting.limits());
    if entry.cap.is_some() || entry.window.is_some() {
        return vec![entry];
    }
    match &entry.target {
        Target::Account(id) => vec![of(id).map_or_else(|| entry.clone(), |setting| setting.onto(entry.clone()))],
        Target::Pool(id) => match pools.iter().find(|pool| pool.id == *id) {
            Some(pool) if pool.accounts.iter().any(|account| of(account).is_some()) => {
                let each = |account: &String| {
                    let entry = Use::account(account);
                    of(account).map_or_else(|| entry.clone(), |setting| setting.onto(entry.clone()))
                };
                pool.accounts.iter().map(each).collect()
            }
            _ => vec![entry],
        },
    }
}

fn into_rules(book: &mut RoutingBook, settings: &[AccountSetting]) -> Vec<String> {
    for rule in &mut book.rules {
        rule.uses = std::mem::take(&mut rule.uses).into_iter().flat_map(|entry| limited(entry, &book.pools, settings)).collect();
    }
    let used = |account: &str| book.rules.iter().any(|rule| book.expand(&rule.uses).iter().any(|entry| entry.account == account));
    let unused = settings.iter().filter(|setting| setting.usage_cap.is_some() && !used(&setting.account));
    unused.map(|setting| setting.account.clone()).collect()
}

fn read<T: DeserializeOwned>(rows: &[Value]) -> serde_json::Result<Vec<T>> {
    rows.iter().cloned().map(serde_json::from_value).collect()
}

fn differs<T: serde::Serialize>(kept: &[T], raw: &[Value]) -> serde_json::Result<bool> {
    let now: Vec<Value> = kept.iter().map(serde_json::to_value).collect::<serde_json::Result<_>>()?;
    Ok(now != raw)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upgraded {
    pub book: RoutingBook,
    pub changed: bool,
    pub dropped: Vec<String>,
}

pub fn upgraded(
    rules: Vec<Value>,
    pools: Vec<Value>,
    accounts: Vec<Value>,
    upgrade: &Upgrade,
) -> serde_json::Result<Upgraded> {
    let raw = (rules.clone(), pools.clone());
    let mut settings: Vec<AccountSetting> = read(&accounts)?;
    let rules = rules_of(rules, &mut settings, upgrade)?;
    let mut book = RoutingBook { rules, pools: read(&pools)? };
    let settings = renamed(&mut book, settings, upgrade);
    let dropped = into_rules(&mut book, &settings);
    let changed = !accounts.is_empty() || differs(&book.rules, &raw.0)? || differs(&book.pools, &raw.1)?;
    Ok(Upgraded { book, changed, dropped })
}
