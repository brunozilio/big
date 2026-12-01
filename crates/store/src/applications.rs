use std::collections::BTreeMap;

use database::args;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::schema::next_seq;
use crate::{Result, Store};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub connection: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Choice>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: Fields,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Fields>,
}

pub type Fields = BTreeMap<String, Choice>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

impl Binding {
    pub fn new(connection: &str, value: &str) -> Binding {
        Binding { connection: connection.to_owned(), value: value.to_owned(), ..Binding::default() }
    }

    pub fn is_set(&self) -> bool {
        !self.connection.trim().is_empty()
            && (!self.value.trim().is_empty() || !self.fields.is_empty() || !self.profiles.is_empty())
    }

    pub fn values(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.value.as_str())
            .chain(self.more.iter().map(|choice| choice.value.as_str()))
            .filter(|value| !value.is_empty())
    }

    pub fn holds(&self, value: &str) -> bool {
        !value.is_empty() && self.values().any(|known| known.eq_ignore_ascii_case(value))
    }
}

fn holders(application: &Application) -> impl Iterator<Item = &Binding> {
    application
        .bindings
        .values()
        .chain(application.repositories.iter().flat_map(|repository| repository.bindings.values()))
        .filter(|binding| binding.is_set())
}

pub fn watched(applications: &[Application], connection: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for binding in applications.iter().flat_map(holders).filter(|binding| binding.connection == connection) {
        for value in binding.values() {
            if !found.iter().any(|known| known == value) {
                found.push(value.to_owned());
            }
        }
    }
    found
}

pub type Bindings = BTreeMap<String, Binding>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repository {
    #[serde(default)]
    pub id: String,
    pub directory: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default)]
    pub bindings: Bindings,
    #[serde(rename = "readOnly", default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    #[serde(flatten)]
    pub fields: BTreeMap<String, Value>,
}

impl Repository {
    pub fn bound(&self, capability: &str) -> Option<&Binding> {
        self.bindings.get(capability).filter(|binding| binding.is_set())
    }

    pub fn text(&self, field: &str) -> &str {
        self.fields.get(field).and_then(Value::as_str).unwrap_or_default()
    }

    pub fn lines(&self, field: &str) -> Vec<String> {
        match self.fields.get(field) {
            Some(Value::String(line)) => Some(line.trim()).filter(|line| !line.is_empty()).map(str::to_owned).into_iter().collect(),
            Some(Value::Array(listed)) => listed.iter().filter_map(Value::as_str).map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Application {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub bindings: Bindings,
    #[serde(default)]
    pub repositories: Vec<Repository>,
    #[serde(default)]
    pub env: Environment,
    #[serde(default, skip_serializing_if = "domain::data_policy::Requires::is_empty")]
    pub requires: domain::data_policy::Requires,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub workflow: String,
}

const MOST_ID: usize = 64;
const SETTLED_LETTERS: usize = 31;

pub type Environment = BTreeMap<String, String>;

impl Application {
    pub fn revision(&self) -> String {
        format!("{:016x}", database::fingerprint(&serde_json::to_string(self).unwrap_or_default()))
    }

    pub fn bound(&self, capability: &str) -> Option<&Binding> {
        self.bindings.get(capability).filter(|binding| binding.is_set())
    }

    pub fn connections(&self) -> Vec<&str> {
        let mut found: Vec<&str> = Vec::new();
        for binding in holders(self) {
            if !found.contains(&binding.connection.as_str()) {
                found.push(&binding.connection);
            }
        }
        found
    }
}

const LEGACY: [(&str, &str); 4] =
    [("tracker", "project"), ("tests", "project"), ("security", "project"), ("code", "repo")];

fn legacy_binding(chosen: &Value, capability: &str) -> Option<Value> {
    let connection = chosen["connection"].as_str().filter(|connection| !connection.is_empty())?;
    let field = LEGACY.iter().find(|(name, _)| *name == capability).map_or("project", |(_, field)| *field);
    let value = chosen[field].as_str().filter(|value| !value.is_empty())?;
    Some(json!({ "connection": connection, "value": value }))
}

fn lift(holder: &mut Value, capabilities: &[&str]) -> Vec<(String, Value)> {
    let mut lifted = Vec::new();
    for capability in capabilities {
        let Some(chosen) = holder.as_object_mut().and_then(|fields| fields.remove(*capability)) else { continue };
        if let Some(binding) = legacy_binding(&chosen, capability) {
            lifted.push(((*capability).to_owned(), binding));
        }
    }
    lifted
}

fn bind(holder: &mut Value, capability: String, binding: Value) {
    if !holder["bindings"].is_object() {
        holder["bindings"] = json!({});
    }
    if holder["bindings"][&capability].is_null() {
        holder["bindings"][capability] = binding;
    }
}

fn migrated(mut value: Value) -> Value {
    for (capability, binding) in lift(&mut value, &["tracker", "tests"]) {
        bind(&mut value, capability, binding);
    }
    let shared = lift(&mut value, &["security"]);
    for (at, repository) in value["repositories"].as_array_mut().into_iter().flatten().enumerate() {
        for (capability, binding) in lift(repository, &["code", "security"]) {
            bind(repository, capability, binding);
        }
        if at == 0 {
            for (capability, binding) in shared.clone() {
                bind(repository, capability, binding);
            }
        }
    }
    value
}

pub fn plain_id(id: &str) -> bool {
    let letter = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
    !id.is_empty() && id.len() <= MOST_ID && id.bytes().all(letter) && id.starts_with(|first: char| first.is_ascii_alphanumeric())
}

pub fn settled_id(id: &str) -> String {
    if id.is_empty() || plain_id(id) {
        return id.to_owned();
    }
    format!("r{}", crate::loans::hashed(id).chars().take(SETTLED_LETTERS).collect::<String>())
}

fn read(data: &str) -> Result<Application> {
    let mut found: Application = serde_json::from_value(migrated(serde_json::from_str(data)?))?;
    for repository in &mut found.repositories {
        repository.id = settled_id(&repository.id);
    }
    Ok(found)
}

impl Store {
    pub fn applications(&self) -> Result<Vec<Application>> {
        let rows: Vec<String> =
            self.read(|conn| Ok(conn.all("SELECT data FROM applications ORDER BY position, seq, id", &[])?))?;
        rows.iter().map(|data| read(data)).collect()
    }

    pub fn application(&self, id: &str) -> Result<Option<Application>> {
        let found: Option<String> =
            self.read(|conn| Ok(conn.one("SELECT data FROM applications WHERE id = ?1", args![id])?))?;
        found.map(|data| read(&data)).transpose()
    }

    pub fn save_application(&self, application: &Application) -> Result<()> {
        self.save_application_at(application, None).map(drop)
    }

    pub fn save_application_at(&self, application: &Application, revision: Option<&str>) -> Result<bool> {
        let data = serde_json::to_string(application)?;
        self.write(|conn| {
            if let Some(revision) = revision {
                let kept: Option<String> =
                    conn.one("SELECT data FROM applications WHERE id = ?1", args![application.id])?;
                let kept = kept.map(|data| read(&data)).transpose()?;
                if kept.is_none_or(|kept| kept.revision() != revision) {
                    return Ok(false);
                }
            }
            let next: i64 = conn.one("SELECT COALESCE(MAX(position), -1) + 1 FROM applications", &[])?.unwrap_or(0);
            conn.execute(
                &format!(
                    "INSERT INTO applications (id, position, data, seq) VALUES (?1, ?2, ?3, {})
                     ON CONFLICT (id) DO UPDATE SET data = excluded.data",
                    next_seq("applications")
                ),
                args![application.id, next, data],
            )?;
            Ok(true)
        })
    }

    pub fn delete_application(&self, id: &str) -> Result<bool> {
        Ok(self.write(|conn| Ok(conn.execute("DELETE FROM applications WHERE id = ?1", args![id])?))? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Binding, Choice, plain_id, read, settled_id, watched};

    #[test]
    fn a_stored_repository_id_that_is_not_plain_is_settled_the_same_way_every_time() {
        let long = "a".repeat(65);
        for bad in ["..", "../x", "/etc", "a/b", "a\\b", ".git", "a.b", "a b", "-x", "é", long.as_str(), "a\0b"] {
            assert!(!plain_id(bad), "{bad}");
            let data = serde_json::json!({ "id": "a", "name": "n", "repositories": [{ "id": bad, "directory": "" }] });
            let found = read(&data.to_string()).expect("parsed").repositories[0].id.clone();
            assert!(plain_id(&found), "{bad} became {found}");
            assert_eq!(found, settled_id(bad));
            assert_eq!(settled_id(&found), found);
        }
        for good in ["r1", "0b5f7d70-28c1-4a3f-8b1e-2f6f8d1c9a10", "5f_a"] {
            assert_eq!(settled_id(good), good);
        }
        assert_eq!(settled_id(""), "");
    }

    #[test]
    fn the_choices_saved_before_the_bindings_become_bindings_by_capability() {
        let old = r#"{"id":"a","name":"Web","skipDependabot":false,
            "tracker":{"connection":"c-jira","project":"APP"},
            "security":{"connection":"c-sec","project":"guid"},
            "repositories":[{"id":"r1","directory":"/web","code":{"connection":"c-gh","repo":"acme/web"}},
                            {"id":"r2","directory":"/api","run":"bun dev"}]}"#;
        let found = read(old).expect("parsed");
        assert_eq!(found.bound("tracker"), Some(&Binding::new("c-jira", "APP")));
        assert_eq!(found.bound("security"), None);
        assert_eq!(found.repositories[0].bound("code"), Some(&Binding::new("c-gh", "acme/web")));
        assert_eq!(found.repositories[0].bound("security"), Some(&Binding::new("c-sec", "guid")));
        assert!(found.repositories[1].bindings.is_empty());
        assert_eq!(found.repositories[1].lines("run"), ["bun dev"]);
    }

    #[test]
    fn the_connections_of_a_space_are_each_bound_one_listed_once() {
        let found = read(
            r#"{"name":"Web","bindings":{"tracker":{"connection":"c-jira","value":"APP"},"tests":{"connection":"c-jira","value":"QA"},
            "vault":{"connection":"","value":"x"}},
            "repositories":[{"directory":"/web","bindings":{"code":{"connection":"c-gh","value":"acme/web"}}}]}"#,
        )
        .expect("parsed");
        assert_eq!(found.connections(), ["c-jira", "c-gh"]);
        assert!(found.requires.is_empty());
    }

    #[test]
    fn what_a_space_requires_of_the_models_is_kept_and_left_out_when_empty() {
        let strict = read(r#"{"name":"Web","repositories":[],"requires":{"regions":["eu"],"noTraining":true}}"#).expect("parsed");
        assert_eq!(strict.requires.regions, Some(vec!["eu".to_owned()]));
        assert!(strict.requires.no_training);
        let saved = serde_json::to_value(&strict).expect("saved");
        assert_eq!(saved["requires"], serde_json::json!({ "regions": ["eu"], "noTraining": true }));
        let plain = serde_json::to_value(read(r#"{"name":"Web","repositories":[]}"#).expect("parsed")).expect("saved");
        assert!(plain.get("requires").is_none());
    }

    #[test]
    fn a_change_made_over_another_version_is_refused() {
        let store = crate::Store::in_memory(0).expect("store");
        let mut first = read(r#"{"id":"a","name":"Web","repositories":[]}"#).expect("parsed");
        store.save_application(&first).expect("saved");
        let seen = first.revision();
        first.name = "Site".into();
        assert!(store.save_application_at(&first, Some(&seen)).expect("asked"));
        let mut late = first.clone();
        late.name = "Loja".into();
        assert!(!store.save_application_at(&late, Some(&seen)).expect("asked"));
        assert_eq!(store.application("a").expect("read").expect("kept").name, "Site");
        assert!(store.save_application_at(&late, Some(&first.revision())).expect("asked"));
        late.id = "gone".into();
        assert!(!store.save_application_at(&late, Some(&seen)).expect("asked"), "nor is a removed one brought back");
    }

    #[test]
    fn a_binding_already_on_the_repository_wins_over_the_old_shared_one() {
        let kept = read(
            r#"{"name":"Web","security":{"connection":"c","project":"old"},
            "repositories":[{"directory":"/web","bindings":{"security":{"connection":"c","value":"new"}}}]}"#,
        )
        .expect("parsed");
        assert_eq!(kept.repositories[0].bound("security").map(|binding| binding.value.as_str()), Some("new"));
    }

    #[test]
    fn every_value_bound_to_a_connection_is_watched_once() {
        let mut first = read(r#"{"name":"A","repositories":[]}"#).expect("parsed");
        let mut jira = Binding::new("c-jira", "APP");
        jira.more = vec![Choice { value: "OPS".into(), label: String::new() }];
        first.bindings.insert("tracker".into(), jira);
        let mut second = first.clone();
        second.bindings.insert("tracker".into(), Binding::new("c-jira", "OPS"));
        second.bindings.insert("tests".into(), Binding::new("c-tests", "QA"));
        assert_eq!(watched(&[first.clone(), second], "c-jira"), ["APP", "OPS"]);
        assert!(first.bindings["tracker"].holds("ops"));
        assert!(!first.bindings["tracker"].holds(""));
    }
}
