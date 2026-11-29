use domain::Language;
use domain::principal::UserId;
use domain::routing_rules::{Facts, Known, ROLE, Run};
use domain::tenancy::Owner;
use domain::workflow::{ItemId, WorkItem};
use store::Store;
use store::ownership::APPLICATION;

#[derive(Debug)]
pub struct Seen<'a> {
    store: &'a Store,
    run: Run<'a>,
    item: Option<WorkItem>,
    owner: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

#[derive(Debug)]
pub struct Catalog<'a> {
    pub store: &'a Store,
    pub workflows: Vec<String>,
    pub language: Language,
    pub now: i64,
}

type Values = fn(&Catalog<'_>) -> store::Result<Vec<Choice>>;

#[derive(Debug)]
pub struct Field {
    pub key: &'static str,
    label: [&'static str; 3],
    values: Values,
    facts: fn(&Seen<'_>) -> Vec<String>,
}

impl Field {
    pub fn label(&self, language: Language) -> &'static str {
        let [english, spanish, portuguese] = self.label;
        language.pick(english, spanish, portuguese)
    }

    pub fn values(&self, catalog: &Catalog<'_>) -> store::Result<Vec<Choice>> {
        (self.values)(catalog)
    }
}

pub const FIELDS: &[Field] = &[
    Field { key: "person", label: ["Person", "Persona", "Pessoa"], values: people, facts: person_fact },
    Field { key: "team", label: ["Team", "Equipo", "Time"], values: teams, facts: team_facts },
    Field { key: ROLE, label: ["Role", "Rol", "Papel"], values: roles, facts: |seen| own(seen.run.role) },
    Field {
        key: "application",
        label: ["Application", "Aplicación", "Aplicação"],
        values: applications,
        facts: application_fact,
    },
    Field {
        key: "workflow",
        label: ["Workflow", "Flujo de trabajo", "Fluxo"],
        values: workflows,
        facts: |seen| seen.item.as_ref().map(|item| item.workflow.clone()).into_iter().collect(),
    },
    Field {
        key: "provider",
        label: ["Provider", "Proveedor", "Provedor"],
        values: providers,
        facts: |seen| own(seen.run.provider),
    },
];

fn own(value: Option<&str>) -> Vec<String> {
    value.map(str::to_owned).into_iter().collect()
}

fn choice(id: impl Into<String>, label: impl Into<String>) -> Choice {
    Choice { id: id.into(), label: label.into() }
}

fn people(catalog: &Catalog<'_>) -> store::Result<Vec<Choice>> {
    Ok(catalog
        .store
        .people(catalog.now)?
        .into_iter()
        .map(|person| {
            let principal = person.principal;
            let name = if principal.name.trim().is_empty() { principal.email.clone() } else { principal.name };
            choice(principal.user.as_str(), name)
        })
        .collect())
}

fn teams(catalog: &Catalog<'_>) -> store::Result<Vec<Choice>> {
    Ok(catalog.store.team_names()?.into_iter().map(|(id, name)| choice(id, name)).collect())
}

fn roles(catalog: &Catalog<'_>) -> store::Result<Vec<Choice>> {
    let tiers = agent_engine::tiers::current();
    Ok(tiers.all().iter().map(|tier| choice(tier.name.clone(), tier.label_in(catalog.language))).collect())
}

fn applications(catalog: &Catalog<'_>) -> store::Result<Vec<Choice>> {
    Ok(catalog.store.applications()?.into_iter().map(|application| choice(application.id, application.name)).collect())
}

fn workflows(catalog: &Catalog<'_>) -> store::Result<Vec<Choice>> {
    Ok(catalog.workflows.iter().map(|name| choice(name.clone(), name.clone())).collect())
}

fn providers(_: &Catalog<'_>) -> store::Result<Vec<Choice>> {
    Ok(agent_engine::providers::all()
        .into_iter()
        .map(|provider| {
            choice(provider.id(), agent_engine::providers::name(domain::ModelProvider::named(provider.id())))
        })
        .collect())
}

fn held(store: &Store, owner: &str) -> Option<String> {
    match Owner::parse(owner) {
        Some(Owner::Service(_)) => match store.service_owner(owner) {
            Ok(Some(found)) if found != owner => held(store, &found),
            _ => None,
        },
        _ => Some(owner.to_owned()),
    }
}

fn person_fact(seen: &Seen<'_>) -> Vec<String> {
    let owner = seen.owner.as_deref();
    owner.filter(|owner| Owner::parse(owner).is_none()).map(str::to_owned).into_iter().collect()
}

fn team_of_application(seen: &Seen<'_>) -> Option<String> {
    let application = crate::application::id_of(&seen.item.as_ref()?.input)?;
    let owner = seen.store.recorded_owner(APPLICATION, &application).ok().flatten()?;
    match Owner::parse(&owner) {
        Some(Owner::Team(team)) => Some(team),
        _ => None,
    }
}

fn team_facts(seen: &Seen<'_>) -> Vec<String> {
    let mut teams: Vec<String> = team_of_application(seen).into_iter().collect();
    let owned = match seen.owner.as_deref().map(|owner| (owner, Owner::parse(owner))) {
        Some((_, Some(Owner::Team(team)))) => vec![team],
        Some((person, None)) => {
            let memberships = seen.store.memberships_of(&UserId(person.to_owned())).unwrap_or_default();
            memberships.into_iter().map(|membership| membership.team).collect()
        }
        _ => Vec::new(),
    };
    for team in owned {
        if !teams.contains(&team) {
            teams.push(team);
        }
    }
    teams
}

fn application_fact(seen: &Seen<'_>) -> Vec<String> {
    seen.item.as_ref().and_then(|item| crate::application::id_of(&item.input)).into_iter().collect()
}

pub fn facts(store: &Store, run: Run<'_>) -> Facts {
    let item = run.item.and_then(|item| store.item(&ItemId::from(item)).ok().flatten());
    let owner = match &item {
        Some(item) => Some(crate::owners::of(store, item)),
        None => run.owner.map(str::to_owned),
    };
    let seen = Seen { store, run, item, owner: owner.and_then(|owner| held(store, &owner)) };
    let mut facts = Facts::default();
    for field in FIELDS {
        facts.set(field.key, (field.facts)(&seen));
    }
    facts
}

pub fn known(catalog: &Catalog<'_>, accounts: Vec<String>) -> store::Result<Known> {
    let fields = FIELDS
        .iter()
        .map(|field| Ok((field.key.to_owned(), field.values(catalog)?.into_iter().map(|choice| choice.id).collect())))
        .collect::<store::Result<_>>()?;
    Ok(Known { accounts, fields })
}

#[cfg(test)]
mod tests {
    use domain::tenancy::TeamRole;

    use super::*;

    fn seen(store: &Store, owner: &str) -> Facts {
        facts(store, Run { owner: Some(owner), role: Some("small"), provider: Some("p"), ..Run::default() })
    }

    #[test]
    fn a_run_is_described_by_the_declared_fields() {
        let store = Store::in_memory(100).expect("store");
        let ana = UserId("ana".into());
        store.create_team("a", "A").expect("team");
        store.create_team("b", "B").expect("team");
        store.set_member("b", &ana, TeamRole::Member).expect("member");
        let facts = seen(&store, "ana");
        assert_eq!(facts.of("person"), ["ana"]);
        assert_eq!(facts.of("team"), ["b"]);
        assert_eq!((facts.of(ROLE), facts.of("provider")), (&["small".to_owned()][..], &["p".to_owned()][..]));
        assert!(facts.of("application").is_empty() && facts.of("workflow").is_empty());
        let team = seen(&store, "team:a");
        assert_eq!((team.of("person").len(), team.of("team")), (0, &["a".to_owned()][..]));
        assert!(seen(&store, "org").of("team").is_empty());
    }

    #[test]
    fn every_field_has_a_unique_key_and_a_label_in_each_language() {
        let mut keys: Vec<&str> = FIELDS.iter().map(|field| field.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), FIELDS.len());
        for language in [Language::English, Language::Spanish, Language::Portuguese] {
            assert!(FIELDS.iter().all(|field| !field.label(language).is_empty()));
        }
    }
}
