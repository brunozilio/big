use super::*;

fn info(device: &str, kind: &str) -> DeviceInfo {
    DeviceInfo {
        device_id: device.into(),
        kind: kind.into(),
        name: format!("Probe {device}"),
        platform: "test".into(),
        version: "1".into(),
        offers: vec!["sign-in".into()],
    }
}

fn outbox() -> UnboundedSender<String> {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    std::mem::forget(receiver);
    sender
}

#[test]
fn one_device_of_a_kind_is_used_without_asking_and_several_need_a_choice() {
    let hub = Hub::new();
    assert_eq!(hub.resolve("s", Kind::Of("probe")), Resolved::NoneConnected);
    let first = hub.link(info("a", "probe"), None, outbox());
    hub.link(info("z", "other"), None, outbox());
    assert_eq!(hub.resolve("s", Kind::Of("probe")), Resolved::Device("a".into()));
    hub.link(info("b", "probe"), None, outbox());
    assert!(matches!(hub.resolve("s", Kind::Of("probe")), Resolved::Several(list) if list.len() == 2));
    assert!(hub.choose("s", Kind::Of("probe"), "b"));
    assert!(!hub.choose("s", Kind::Of("probe"), "z"));
    assert_eq!(hub.resolve("s", Kind::Of("probe")), Resolved::Device("b".into()));
    assert!(matches!(hub.resolve("other", Kind::Of("probe")), Resolved::Several(_)));
    hub.unlink(first);
    assert_eq!(hub.resolve("other", Kind::Of("probe")), Resolved::Device("b".into()));
    assert_eq!(hub.visible("s", Kind::Offering("sign-in")).len(), 2);
    assert_eq!(hub.visible("s", Kind::Any).len(), 2);
}

#[test]
fn a_call_gets_the_answer_with_its_id_only_from_its_device_and_fails_when_it_leaves() {
    let hub = Hub::new();
    let (outbox, mut inbox) = tokio::sync::mpsc::unbounded_channel();
    let connection = hub.link(info("a", "probe"), None, outbox);
    hub.link(info("b", "probe"), None, self::outbox());
    let answering = hub.clone();
    let worker = std::thread::spawn(move || {
        let sent: Value = serde_json::from_str(&inbox.blocking_recv().unwrap_or_default()).unwrap_or_default();
        let id = sent["id"].as_u64().unwrap_or_default();
        answering.answer("b", id, Ok(json!({ "echo": "intruder" })));
        answering.answer("a", id, Ok(json!({ "echo": sent["tool"] })));
        let second: Value = serde_json::from_str(&inbox.blocking_recv().unwrap_or_default()).unwrap_or_default();
        assert!(second["id"].is_u64());
        answering.unlink(connection);
    });
    let answer = hub.call("a", json!({ "type": "call", "tool": "look" }), Duration::from_secs(5));
    assert_eq!(answer, Ok(json!({ "echo": "look" })));
    let gone = hub.call("a", json!({ "type": "call", "tool": "look" }), Duration::from_secs(5));
    assert_eq!(gone, Err(DISCONNECTED.to_owned()));
    worker.join().unwrap_or_default();
    assert!(hub.call("nobody", json!({}), Duration::from_millis(10)).is_err());
}

#[test]
fn a_silent_device_times_out() {
    let hub = Hub::new();
    hub.link(info("a", "probe"), None, outbox());
    let answer = hub.call("a", json!({ "type": "call" }), Duration::from_millis(20));
    assert!(answer.is_err_and(|error| error.contains("did not answer")));
}

#[test]
fn with_a_scope_each_session_sees_only_the_devices_of_its_owner() {
    let hub = Hub::new();
    hub.link(info("a", "probe"), Some("ana".into()), outbox());
    hub.link(info("b", "probe"), Some("bia".into()), outbox());
    hub.link(info("c", "probe"), None, outbox());
    assert!(matches!(hub.resolve("s", Kind::Of("probe")), Resolved::Several(list) if list.len() == 3));
    hub.scoped(Arc::new(|key: &str| match key {
        "of-ana" => Some("ana".to_owned()),
        "of-bia" => Some("bia".to_owned()),
        _ => None,
    }));
    assert_eq!(hub.resolve("of-ana", Kind::Of("probe")), Resolved::Device("a".into()));
    assert_eq!(hub.resolve("of-bia", Kind::Of("probe")), Resolved::Device("b".into()));
    assert_eq!(hub.resolve("nobody", Kind::Of("probe")), Resolved::NoneConnected);
    assert!(!hub.choose("of-ana", Kind::Of("probe"), "b"));
    assert_eq!(hub.owned_by("bia").len(), 1);
    hub.unlink_device("ana", "a");
    assert_eq!(hub.resolve("of-ana", Kind::Of("probe")), Resolved::NoneConnected);
}

#[test]
fn a_reconnecting_device_replaces_its_old_link() {
    let hub = Hub::new();
    hub.link(info("a", "probe"), None, outbox());
    hub.link(info("a", "probe"), None, outbox());
    assert_eq!(hub.devices().len(), 1);
}

#[test]
fn pairing_picks_the_device_that_accepts_renames_it_and_only_asked_devices_count() {
    let hub = Hub::new();
    let (outbox, mut inbox) = tokio::sync::mpsc::unbounded_channel();
    hub.link(info("a", "probe"), None, outbox);
    hub.link(info("z", "other"), None, self::outbox());
    let answering = hub.clone();
    let worker = std::thread::spawn(move || {
        let sent: Value = serde_json::from_str(&inbox.blocking_recv().unwrap_or_default()).unwrap_or_default();
        let id = sent["id"].as_u64().unwrap_or_default();
        answering.paired(id, "z", "Intruder");
        answering.paired(id, "a", "Desk");
    });
    let paired = hub.pair("s", Kind::Of("probe"), Duration::from_secs(5));
    worker.join().unwrap_or_default();
    assert_eq!(paired.map(|device| device.name), Ok("Desk".to_owned()));
    assert_eq!(hub.chosen("s", Kind::Of("probe")), Some("a".to_owned()));
    assert!(
        hub.pair("s", Kind::Of("missing"), Duration::from_millis(10)).is_err_and(|error| error.contains("missing"))
    );
}

#[test]
fn pushes_reach_only_linked_devices_and_kept_state_is_per_kind() {
    let hub = Hub::new();
    assert!(!hub.push("a", &json!({ "type": "sign-in" })));
    hub.link(info("a", "probe"), None, outbox());
    assert!(hub.push("a", &json!({ "type": "sign-in" })));
    hub.remember("probe", "tabs", json!({ "7": "x.test" }));
    assert_eq!(hub.recall("probe", "tabs"), json!({ "7": "x.test" }));
    assert_eq!(hub.recall("other", "tabs"), Value::Null);
    hub.remember("probe", "tabs", Value::Null);
    assert_eq!(hub.recall("probe", "tabs"), Value::Null);
    hub.captured("f1", json!({ "status": 200 }));
    assert_eq!(hub.take_captured("f1"), Some(json!({ "status": 200 })));
    assert_eq!(hub.take_captured("f1"), None);
}

#[test]
fn the_messages_name_the_kind_and_the_devices() {
    assert!(none_connected("probe").contains("No probe device"));
    assert!(none_connected("").contains("No device"));
    let told = several("probe", &[info("a", "probe"), info("b", "probe")]);
    assert!(told.contains("Probe a (a, test)") && told.contains("Probe b (b, test)"));
}
