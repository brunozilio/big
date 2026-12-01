use std::collections::BTreeSet;

use domain::workflow::WorkItem;
use serde::Deserialize;
use serde_json::Value;

use crate::shared::Shared;
use crate::{git, repos};

pub const FILES: &str = "files";

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Declared {
    pub wake: Option<bool>,
    pub exchange: Option<usize>,
    pub wakes: Option<usize>,
    pub to: Option<Vec<String>>,
    pub from: Option<Vec<String>>,
    pub related: Vec<String>,
}

impl Declared {
    pub fn read(shape: &Value) -> Self {
        let given = &shape["messages"];
        if given.is_null() {
            return Self::default();
        }
        serde_json::from_value(given.clone()).unwrap_or_else(|error| {
            tracing::warn!(workflow = %shape["name"], %error, "the workflow's messages are not valid and are left out");
            Self::default()
        })
    }

    pub fn wakes_up(&self) -> bool {
        self.wake.unwrap_or(true)
    }

    pub fn may_write(&self, workflow: &str) -> bool {
        self.to.as_ref().is_none_or(|allowed| allowed.iter().any(|name| name == workflow))
    }

    pub fn may_hear(&self, workflow: &str) -> bool {
        self.from.as_ref().is_none_or(|allowed| allowed.iter().any(|name| name == workflow))
    }
}

pub fn fewest(configured: usize, declared: impl IntoIterator<Item = Option<usize>>) -> usize {
    declared.into_iter().flatten().fold(configured, usize::min)
}

fn at<'a>(value: &'a Value, path: &[&str], found: &mut Vec<&'a Value>) {
    match (value, path) {
        (Value::Array(all), _) => all.iter().for_each(|one| at(one, path, found)),
        (Value::Null, _) => {}
        (_, []) => found.push(value),
        (_, [name, rest @ ..]) => at(&value[*name], rest, found),
    }
}

pub fn values(item: &Value, path: &str) -> BTreeSet<String> {
    let parts: Vec<&str> = path.split('.').collect();
    let mut found = Vec::new();
    at(item, &parts, &mut found);
    let said = found.into_iter().map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned));
    said.filter(|text| !text.is_empty()).collect()
}

pub fn files(shared: &Shared, item: &WorkItem) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for checkout in shared.checkouts(item) {
        let branch = git::head_of(item, &checkout.id);
        let place = shared.config.data.join("worktrees").join(repos::folder(&branch, &checkout.id));
        if !place.is_dir() {
            continue;
        }
        let base = git::base_of(item, &checkout.id).map_or_else(|| "origin/HEAD".to_owned(), |base| format!("origin/{base}"));
        let since = git::run(&place, &["merge-base", "HEAD", &base]).unwrap_or_else(|| "HEAD".to_owned());
        let changed = git::run(&place, &["diff", "--name-only", &since]).unwrap_or_default();
        found.extend(changed.lines().map(|file| format!("{}:{file}", checkout.id)));
    }
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_relates_two_tasks_is_read_from_the_path_the_workflow_declares() {
        let item = json!({ "application": { "id": "app", "repositories": [{ "id": "api" }, { "id": "web" }] }, "n": 3 });
        assert_eq!(values(&item, "application.id"), BTreeSet::from(["app".to_owned()]));
        let both = BTreeSet::from(["api".to_owned(), "web".to_owned()]);
        assert_eq!(values(&item, "application.repositories.id"), both);
        assert_eq!(values(&item, "n"), BTreeSet::from(["3".to_owned()]));
        assert!(values(&item, "missing.id").is_empty());
    }

    #[test]
    fn a_workflow_that_declares_nothing_talks_to_all_and_wakes_up() {
        let nothing = Declared::read(&json!({ "name": "w" }));
        assert!(nothing.wakes_up() && nothing.may_hear("any") && nothing.may_write("any"));
        let narrow = Declared::read(&json!({ "messages": { "wake": false, "from": ["a"], "to": [], "exchange": 5 } }));
        assert!(!narrow.wakes_up() && narrow.may_hear("a") && !narrow.may_hear("b") && !narrow.may_write("a"));
        assert_eq!(fewest(40, [narrow.exchange, nothing.exchange, Some(90)]), 5);
        assert_eq!(Declared::read(&json!({ "messages": { "wake": "x" } })), Declared::default());
    }
}
