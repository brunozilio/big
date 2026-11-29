use serde::Serialize;
use serde_json::Value;

use crate::resources::Origin;

pub(crate) const LINK: &str = "link";
pub(crate) const UNLINK: &str = "unlink";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Grouping {
    pub link: String,
    pub unlink: String,
}

pub(crate) fn grouping(declared: &Value) -> Option<Grouping> {
    let named = |key: &str, fallback: &str| {
        let given = declared[key].as_str().filter(|name| !name.is_empty());
        given.unwrap_or(fallback).to_owned()
    };
    match declared {
        Value::Bool(true) | Value::Object(_) => Some(Grouping { link: named(LINK, LINK), unlink: named(UNLINK, UNLINK) }),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub name: String,
    pub declared: bool,
    pub rank: u8,
}

pub(crate) fn rank(origin: Origin, linked: bool) -> u8 {
    match origin {
        Origin::Repo => 0,
        Origin::Factory => 1,
        Origin::User => 2,
        Origin::Builtin if linked => 3,
        Origin::Builtin => 4,
    }
}

fn highest(candidates: &[Candidate]) -> Option<&Candidate> {
    candidates.iter().filter(|candidate| candidate.declared).min_by_key(|candidate| candidate.rank)
}

pub(crate) fn declared(candidates: &[Candidate]) -> Option<String> {
    highest(candidates).map(|candidate| candidate.name.clone())
}

pub(crate) fn pick(candidates: &[Candidate], configured: &str) -> Option<String> {
    let named = || candidates.iter().find(|candidate| candidate.name == configured);
    highest(candidates).or_else(named).map(|candidate| candidate.name.clone())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Candidate, Grouping, declared, grouping, pick, rank};
    use crate::resources::Origin;

    fn candidate(name: &str, declared: bool, origin: Origin, linked: bool) -> Candidate {
        Candidate { name: name.to_owned(), declared, rank: rank(origin, linked) }
    }

    #[test]
    fn the_highest_layer_wins_among_the_workflows_that_declare_themselves_the_default() {
        let listed = [
            candidate("shipped", true, Origin::Builtin, false),
            candidate("linked", true, Origin::Builtin, true),
            candidate("mine", true, Origin::User, false),
            candidate("factory", true, Origin::Factory, false),
            candidate("plain", false, Origin::Repo, false),
        ];
        assert_eq!(pick(&listed, "plain").as_deref(), Some("factory"));
        assert_eq!(pick(&listed[..3], "plain").as_deref(), Some("mine"));
        assert_eq!(pick(&listed[..2], "plain").as_deref(), Some("linked"));
        let repo = [candidate("here", true, Origin::Repo, false), listed[2].clone()];
        assert_eq!(pick(&repo, "mine").as_deref(), Some("here"));
    }

    #[test]
    fn on_the_same_layer_the_first_listed_declaration_wins() {
        let listed = [candidate("first", true, Origin::User, false), candidate("second", true, Origin::User, false)];
        assert_eq!(pick(&listed, "second").as_deref(), Some("first"));
    }

    #[test]
    fn without_a_declaration_the_configured_name_is_the_default_when_it_exists() {
        let listed = [candidate("one", false, Origin::Builtin, false), candidate("two", false, Origin::User, false)];
        assert_eq!(pick(&listed, "two").as_deref(), Some("two"));
        assert_eq!(pick(&listed, "absent"), None);
        assert_eq!(pick(&[], "two"), None);
    }

    #[test]
    fn a_declaration_alone_names_the_workflow_and_nothing_is_named_without_one() {
        let listed = [
            candidate("plain", false, Origin::Repo, false),
            candidate("linked", true, Origin::Builtin, true),
            candidate("mine", true, Origin::User, false),
        ];
        assert_eq!(declared(&listed).as_deref(), Some("mine"));
        assert_eq!(declared(&listed[..1]), None);
        assert_eq!(declared(&[]), None);
    }

    #[test]
    fn grouping_takes_the_declared_commands_and_true_keeps_the_usual_ones() {
        let usual = Grouping { link: "link".into(), unlink: "unlink".into() };
        assert_eq!(grouping(&json!(true)), Some(usual.clone()));
        assert_eq!(grouping(&json!({})), Some(usual));
        let named = grouping(&json!({ "link": "join", "unlink": "leave" }));
        assert_eq!(named, Some(Grouping { link: "join".into(), unlink: "leave".into() }));
        assert_eq!(grouping(&json!({ "link": "join" })).map(|found| found.unlink).as_deref(), Some("unlink"));
        assert_eq!(grouping(&json!(false)), None);
        assert_eq!(grouping(&json!(null)), None);
    }
}
