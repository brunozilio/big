use serde_json::Value;

use super::workflow_run::{Answer, Replies, key, matches};

const VECTORS: &str = "sdk/conformance/replies.json";

fn vectors() -> Value {
    let text = super::builtin_text(VECTORS).expect("the conformance vectors ship with the sdk");
    serde_json::from_str(&text).expect("the conformance vectors are json")
}

fn listed<'a>(vectors: &'a Value, name: &str) -> &'a Vec<Value> {
    let list = vectors[name].as_array().expect("a list of vectors");
    assert!(!list.is_empty(), "{name} holds vectors");
    list
}

fn expected(step: &Value) -> Result<Answer, String> {
    if let Some(value) = step.get("ok") {
        return Ok(Answer::Ok(value.clone()));
    }
    if let Some(error) = step.get("error") {
        return Ok(Answer::Failed(error.clone()));
    }
    if step["unanswered"] == true {
        return Ok(Answer::Held);
    }
    Err(step["fails"].as_str().expect("a step says ok, error, unanswered or fails").to_owned())
}

#[test]
fn the_shipped_vectors_name_the_key_of_each_command() {
    for vector in listed(&vectors(), "keys") {
        assert_eq!(key(&vector["command"]), vector["key"].as_str().expect("key"), "{vector}");
    }
}

#[test]
fn the_shipped_vectors_say_which_patterns_match() {
    for vector in listed(&vectors(), "matches") {
        assert_eq!(matches(&vector["pattern"], &vector["actual"]), vector["matches"] == true, "{vector}");
    }
}

#[test]
fn the_shipped_vectors_answer_each_command_in_turn() {
    for case in listed(&vectors(), "cases") {
        let name = case["name"].as_str().expect("name");
        let mut replies = Replies::new(&case["fixtures"]);
        for step in case["steps"].as_array().expect("steps") {
            let given = replies.answer(&step["command"]);
            match (expected(step), given) {
                (Err(wanted), Err(said)) => assert!(said.contains(&wanted), "{name}: {said} names {wanted}"),
                (wanted, given) => assert_eq!(given, wanted, "{name}: {step}"),
            }
        }
    }
}
