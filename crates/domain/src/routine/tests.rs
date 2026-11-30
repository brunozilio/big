use serde_json::json;

use super::*;

fn routine() -> Routine {
    Routine::read(json!({
        "id": "r1", "version": 1, "status": "active", "owner": "ana", "workflow": "report",
        "cron": "0 9 * * 1", "zone": "America/Sao_Paulo", "target": { "person": "ana" },
        "from": 100, "until": 200, "created": 50, "at": 50,
    }))
    .expect("routine")
}

#[test]
fn a_routine_without_schema_is_read_as_the_first_one_and_a_newer_one_is_refused() {
    let read = routine();
    assert_eq!(read.schema_version, SCHEMA_VERSION);
    assert_eq!(serde_json::to_value(&read).expect("json")["schemaVersion"], SCHEMA_VERSION);
    let mut newer = serde_json::to_value(&read).expect("json");
    newer["schemaVersion"] = json!(SCHEMA_VERSION + 1);
    assert!(Routine::read(newer).is_err());
}

#[test]
fn the_window_says_when_the_routine_is_in_force_and_when_it_expired() {
    let read = routine();
    assert!(!read.in_force(99));
    assert!(read.in_force(100) && read.in_force(200));
    assert!(!read.in_force(201));
    assert!(!read.expired(200) && read.expired(201));
    assert!(read.window_error().is_none());
    assert!(Routine { from: Some(300), ..read }.window_error().is_some());
}

#[test]
fn the_statuses_have_stable_names() {
    for status in Status::ALL {
        assert_eq!(Status::named(status.as_str()), Some(status));
        assert_eq!(serde_json::to_value(status).expect("json"), status.as_str());
    }
    assert!(Status::Active.is_live() && !Status::Updated.is_live());
}
