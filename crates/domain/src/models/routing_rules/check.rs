use super::{AiRule, RoutingBook, Target};

#[derive(Debug, Clone, Default)]
pub struct Known {
    pub accounts: Vec<String>,
    pub fields: Vec<(String, Vec<String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    NoId,
    SameId(String),
    NoUse(String),
    UnknownAccount(String, String),
    UnknownPool(String, String),
    UnknownField(String, String),
    NoValues(String, String),
    UnknownValue(String, String, String),
    NoPoolId,
    SamePool(String),
    Cap(String),
}

impl Invalid {
    pub fn said(&self) -> [String; 3] {
        match self {
            Self::NoId => [
                "Each rule needs an id.".into(),
                "Cada regla necesita un id.".into(),
                "Cada regra precisa de um id.".into(),
            ],
            Self::SameId(id) => [
                format!("Two rules have the id {id}."),
                format!("Dos reglas tienen el id {id}."),
                format!("Duas regras têm o id {id}."),
            ],
            Self::NoUse(rule) => [
                format!("The rule \"{rule}\" needs at least one AI account or pool."),
                format!("La regla \"{rule}\" necesita al menos una cuenta de IA o un grupo."),
                format!("A regra \"{rule}\" precisa de pelo menos uma conta de IA ou um grupo."),
            ],
            Self::UnknownAccount(owner, account) => [
                format!("\"{owner}\" names an AI account that is not connected: {account}."),
                format!("\"{owner}\" nombra una cuenta de IA que no está conectada: {account}."),
                format!("\"{owner}\" nomeia uma conta de IA que não está conectada: {account}."),
            ],
            Self::UnknownPool(rule, pool) => [
                format!("The rule \"{rule}\" names a pool that does not exist: {pool}."),
                format!("La regla \"{rule}\" nombra un grupo que no existe: {pool}."),
                format!("A regra \"{rule}\" nomeia um grupo que não existe: {pool}."),
            ],
            Self::UnknownField(rule, field) => [
                format!("The rule \"{rule}\" uses a condition that does not exist: {field}."),
                format!("La regla \"{rule}\" usa una condición que no existe: {field}."),
                format!("A regra \"{rule}\" usa uma condição que não existe: {field}."),
            ],
            Self::NoValues(rule, field) => [
                format!("A condition on {field} of the rule \"{rule}\" needs at least one value."),
                format!("Una condición de {field} de la regla \"{rule}\" necesita al menos un valor."),
                format!("Uma condição de {field} da regra \"{rule}\" precisa de pelo menos um valor."),
            ],
            Self::UnknownValue(rule, field, value) => [
                format!("The rule \"{rule}\" names a {field} that does not exist: {value}."),
                format!("La regla \"{rule}\" nombra un valor de {field} que no existe: {value}."),
                format!("A regra \"{rule}\" nomeia um valor de {field} que não existe: {value}."),
            ],
            Self::NoPoolId => [
                "Each pool needs an id.".into(),
                "Cada grupo necesita un id.".into(),
                "Cada grupo precisa de um id.".into(),
            ],
            Self::SamePool(id) => [
                format!("Two pools have the id {id}."),
                format!("Dos grupos tienen el id {id}."),
                format!("Dois grupos têm o id {id}."),
            ],
            Self::Cap(rule) => [
                format!("A usage limit of the rule \"{rule}\" must be between 1 and 100%."),
                format!("Un límite de uso de la regla \"{rule}\" debe estar entre 1 y 100%."),
                format!("Um limite de uso da regra \"{rule}\" deve ficar entre 1 e 100%."),
            ],
        }
    }
}

fn unique<'a>(ids: impl Iterator<Item = &'a str>, empty: Invalid, same: fn(String) -> Invalid) -> Result<(), Invalid> {
    let mut seen: Vec<&str> = Vec::new();
    for id in ids {
        if id.trim().is_empty() {
            return Err(empty);
        }
        if seen.contains(&id) {
            return Err(same(id.to_owned()));
        }
        seen.push(id);
    }
    Ok(())
}

fn conditions(rule: &AiRule, known: &Known) -> Result<(), Invalid> {
    for condition in &rule.when {
        let Some((_, values)) = known.fields.iter().find(|(key, _)| *key == condition.field) else {
            return Err(Invalid::UnknownField(rule.shown(), condition.field.clone()));
        };
        if condition.values.is_empty() {
            return Err(Invalid::NoValues(rule.shown(), condition.field.clone()));
        }
        if let Some(value) = condition.values.iter().find(|value| !values.contains(value)) {
            return Err(Invalid::UnknownValue(rule.shown(), condition.field.clone(), value.clone()));
        }
    }
    Ok(())
}

fn uses(rule: &AiRule, book: &RoutingBook, known: &Known) -> Result<(), Invalid> {
    if rule.uses.is_empty() {
        return Err(Invalid::NoUse(rule.shown()));
    }
    for entry in &rule.uses {
        if entry.cap.is_some_and(|cap| !(1..=100).contains(&cap)) {
            return Err(Invalid::Cap(rule.shown()));
        }
        match &entry.target {
            Target::Pool(id) if !book.pools.iter().any(|pool| pool.id == *id) => {
                return Err(Invalid::UnknownPool(rule.shown(), id.clone()));
            }
            Target::Account(id) if !known.accounts.contains(id) => {
                return Err(Invalid::UnknownAccount(rule.shown(), id.clone()));
            }
            Target::Pool(_) | Target::Account(_) => {}
        }
    }
    Ok(())
}

pub fn validate(book: &RoutingBook, known: &Known) -> Result<(), Invalid> {
    unique(book.rules.iter().map(|rule| rule.id.as_str()), Invalid::NoId, Invalid::SameId)?;
    unique(book.pools.iter().map(|pool| pool.id.as_str()), Invalid::NoPoolId, Invalid::SamePool)?;
    for pool in &book.pools {
        if let Some(account) = pool.accounts.iter().find(|account| !known.accounts.contains(account)) {
            let shown = if pool.name.trim().is_empty() { pool.id.clone() } else { pool.name.clone() };
            return Err(Invalid::UnknownAccount(shown, account.clone()));
        }
    }
    for rule in &book.rules {
        conditions(rule, known)?;
        uses(rule, book, known)?;
    }
    Ok(())
}
