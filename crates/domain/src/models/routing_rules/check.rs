use super::{AiRule, SubjectKind};

#[derive(Debug, Clone, Default)]
pub struct Known {
    pub accounts: Vec<String>,
    pub roles: Vec<String>,
    pub people: Vec<String>,
    pub teams: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    NoId,
    SameId(String),
    NoSubject(String),
    UnknownPerson(String, String),
    UnknownTeam(String, String),
    UnknownRole(String, String),
    NoAccount(String),
    UnknownAccount(String, String),
    Cap(String),
    TwoOrgRules(String),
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
            Self::NoSubject(rule) => [
                format!("The rule \"{rule}\" applies to no one: pick a person, a team or the organization."),
                format!("La regla \"{rule}\" no se aplica a nadie: elige una persona, un equipo o la organización."),
                format!("A regra \"{rule}\" não vale para ninguém: escolha uma pessoa, um time ou a organização."),
            ],
            Self::UnknownPerson(rule, id) => [
                format!("The rule \"{rule}\" names a person who does not exist: {id}."),
                format!("La regla \"{rule}\" nombra a una persona que no existe: {id}."),
                format!("A regra \"{rule}\" nomeia uma pessoa que não existe: {id}."),
            ],
            Self::UnknownTeam(rule, id) => [
                format!("The rule \"{rule}\" names a team that does not exist: {id}."),
                format!("La regla \"{rule}\" nombra un equipo que no existe: {id}."),
                format!("A regra \"{rule}\" nomeia um time que não existe: {id}."),
            ],
            Self::UnknownRole(rule, role) => [
                format!("The rule \"{rule}\" names a role that does not exist: {role}."),
                format!("La regla \"{rule}\" nombra un rol que no existe: {role}."),
                format!("A regra \"{rule}\" nomeia um papel que não existe: {role}."),
            ],
            Self::NoAccount(rule) => [
                format!("The rule \"{rule}\" needs at least one AI account."),
                format!("La regla \"{rule}\" necesita al menos una cuenta de IA."),
                format!("A regra \"{rule}\" precisa de pelo menos uma conta de IA."),
            ],
            Self::UnknownAccount(rule, account) => [
                format!("The rule \"{rule}\" names an AI account that is not connected: {account}."),
                format!("La regla \"{rule}\" nombra una cuenta de IA que no está conectada: {account}."),
                format!("A regra \"{rule}\" nomeia uma conta de IA que não está conectada: {account}."),
            ],
            Self::Cap(rule) => [
                format!("The usage limit of the rule \"{rule}\" must be between 1 and 100%."),
                format!("El límite de uso de la regla \"{rule}\" debe estar entre 1 y 100%."),
                format!("O limite de uso da regra \"{rule}\" deve ficar entre 1 e 100%."),
            ],
            Self::TwoOrgRules(role) => [
                format!("Only one rule for the whole organization may cover {role}."),
                format!("Solo una regla para toda la organización puede cubrir {role}."),
                format!("Só uma regra para a organização inteira pode cobrir {role}."),
            ],
        }
    }
}

fn shown(rule: &AiRule) -> String {
    if rule.name.trim().is_empty() { rule.id.clone() } else { rule.name.clone() }
}

fn subjects(rule: &AiRule, known: &Known) -> Result<(), Invalid> {
    if rule.subjects.is_empty() {
        return Err(Invalid::NoSubject(shown(rule)));
    }
    for subject in &rule.subjects {
        let id = subject.id.clone().unwrap_or_default();
        match subject.kind {
            SubjectKind::Person if !known.people.contains(&id) => return Err(Invalid::UnknownPerson(shown(rule), id)),
            SubjectKind::Team if !known.teams.contains(&id) => return Err(Invalid::UnknownTeam(shown(rule), id)),
            _ => {}
        }
    }
    Ok(())
}

fn one(rule: &AiRule, known: &Known) -> Result<(), Invalid> {
    if rule.id.trim().is_empty() {
        return Err(Invalid::NoId);
    }
    subjects(rule, known)?;
    if let Some(role) = rule.role.as_ref().filter(|role| !known.roles.iter().any(|key| key.eq_ignore_ascii_case(role)))
    {
        return Err(Invalid::UnknownRole(shown(rule), role.clone()));
    }
    if rule.accounts.is_empty() {
        return Err(Invalid::NoAccount(shown(rule)));
    }
    if let Some(account) = rule.accounts.iter().find(|account| !known.accounts.contains(account)) {
        return Err(Invalid::UnknownAccount(shown(rule), account.clone()));
    }
    if !(1..=100).contains(&rule.usage_cap) {
        return Err(Invalid::Cap(shown(rule)));
    }
    Ok(())
}

pub fn validate(rules: &[AiRule], known: &Known, every_role: &str) -> Result<(), Invalid> {
    let mut ids: Vec<&str> = Vec::new();
    let mut org_roles: Vec<Option<String>> = Vec::new();
    for rule in rules {
        one(rule, known)?;
        if ids.contains(&rule.id.as_str()) {
            return Err(Invalid::SameId(rule.id.clone()));
        }
        ids.push(&rule.id);
        if rule.is_org() {
            let role = rule.role.as_deref().map(str::to_ascii_lowercase);
            if org_roles.contains(&role) {
                return Err(Invalid::TwoOrgRules(role.unwrap_or_else(|| every_role.to_owned())));
            }
            org_roles.push(role);
        }
    }
    Ok(())
}
