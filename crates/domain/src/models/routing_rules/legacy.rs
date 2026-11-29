use serde::Deserialize;
use serde_json::Value;

use super::{AccountSetting, AiRule, Condition, ROLE, Spread};

const OLD_CAP: u32 = 90;
const PERSON: &str = "person";
const TEAM: &str = "team";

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

fn split(old: OldRule) -> Vec<(u8, AiRule)> {
    let mut role: Vec<Condition> = Vec::new();
    if let Some(named) = old.role.as_deref().map(str::trim).filter(|named| !named.is_empty()) {
        role.push(Condition::new(ROLE, &[named]));
    }
    let base = AiRule {
        id: old.id.clone(),
        name: old.name.clone(),
        when: role.clone(),
        uses: old.accounts.clone(),
        model: old.model.clone(),
        spread: old.spread,
    };
    if old.subjects.iter().any(|subject| subject.kind == "org") {
        return vec![(2, base)];
    }
    let (people, teams) = (ids_of(&old, PERSON), ids_of(&old, TEAM));
    let mut parts: Vec<(u8, AiRule)> = Vec::new();
    for (level, field, values) in [(0, PERSON, people), (1, TEAM, teams)] {
        if values.is_empty() {
            continue;
        }
        let mut rule = base.clone();
        if !parts.is_empty() {
            rule.id = format!("{}-{field}", old.id);
        }
        rule.when.insert(0, Condition { field: field.to_owned(), values });
        parts.push((level, rule));
    }
    if parts.is_empty() { vec![(2, base)] } else { parts }
}

fn lower_cap(accounts: &mut Vec<AccountSetting>, reference: &str, cap: u32) {
    match accounts.iter_mut().find(|setting| setting.reference == reference) {
        Some(setting) => setting.usage_cap = Some(setting.usage_cap.map_or(cap, |own| own.min(cap))),
        None => accounts.push(AccountSetting { reference: reference.to_owned(), usage_cap: Some(cap) }),
    }
}

pub fn upgraded(rows: Vec<Value>, accounts: &mut Vec<AccountSetting>) -> serde_json::Result<(Vec<AiRule>, bool)> {
    if !rows.iter().any(is_old) {
        let rules = rows.into_iter().map(serde_json::from_value).collect::<serde_json::Result<_>>()?;
        return Ok((rules, false));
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
        ranked.extend(split(old));
    }
    ranked.sort_by_key(|(level, _)| *level);
    Ok((ranked.into_iter().map(|(_, rule)| rule).collect(), true))
}
