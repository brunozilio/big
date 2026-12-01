use serde_json::json;

use super::*;

fn join(client: u64, folder: &str, owner: Option<&str>, circle: &[&str]) -> String {
    let circle: Vec<String> = circle.iter().map(|key| (*key).to_owned()).collect();
    register(client, &Joining { cwd: Path::new(folder), owner, circle: &circle })
}

fn names(client: u64) -> Vec<String> {
    visible(client).into_iter().map(|peer| peer.name).collect()
}

#[test]
fn open_sessions_message_each_other() {
    let mine: &[&str] = &["owner-a"];
    let me = join(9401, "/work/api", Some("owner-a"), mine);
    let other = join(9402, "/work/web", Some("owner-a"), mine);
    assert_eq!((me.as_str(), other.as_str()), ("api-9401", "web-9402"));
    assert_eq!(join(9401, "/work/api2", Some("owner-a"), mine), "api-9401", "the name stays");

    assert_eq!(send(9401, "web-9402", "is the API up?"), Ok("web-9402".into()));
    assert_eq!(super::super::inbox::take(9402), [Notice::new("session api-9401", "is the API up?")]);
    let gone = send(9401, "gone-9403", "hi").expect_err("a session that is not open is out of reach");
    assert_eq!(gone.to_string(), "No session gone-9403. Open now: web-9402");
    assert_eq!(send(9401, "api-9401", "me"), Err(PeerError::ThisSession));
    assert_eq!(PeerError::ThisSession.to_string(), "That is this session.");
    let alone = PeerError::NoSuchSession { to: "web-1".into(), open: Vec::new() };
    assert_eq!(alone.to_string(), "No session web-1. Open now: none");
    let mut workspace = Workspace::new("/work/api");
    workspace.credentials.client = 9401;
    let effects = SessionMessage.effects(&json!({"to": "web-9402", "message": "deploy?"}), &workspace);
    assert_eq!(effects, [super::super::Effect::Session { to: "web-9402".into() }]);
    assert!(!effects[0].acts(), "a session within reach is messaged without asking");
    let sent = SessionMessage.run(&json!({"to": "web-9402", "message": "deploy?"}), &workspace);
    assert!(!sent.is_error, "{sent:?}");
    assert_eq!(super::super::inbox::take(9402)[0].text, "deploy?");
    for client in [9401, 9402] {
        forget(client);
    }
}

#[test]
fn a_session_reaches_only_what_its_owner_sees() {
    join(9411, "/work/ana", Some("ana-9411"), &["ana-9411", "group:g9411"]);
    join(9412, "/work/bia", Some("bia-9411"), &["bia-9411", "group:g9411"]);
    join(9413, "/work/shared", Some("service:agent:dev-9411"), &["service:agent:dev-9411", "group:g9411"]);
    join(9414, "/work/other", Some("service:agent:dev-9414"), &["service:agent:dev-9414", "group:g9414"]);

    assert_eq!(names(9411), ["ana-9411", "shared-9413"], "a colleague's own session stays hers");
    assert_eq!(names(9412), ["bia-9412", "shared-9413"]);
    assert_eq!(names(9414), ["other-9414"], "another group sees nothing here");
    assert!(matches!(send(9411, "bia-9412", "hi"), Err(PeerError::NoSuchSession { .. })));
    assert!(super::super::inbox::take(9412).is_empty());
    assert!(names(9499).is_empty(), "a session that is not listed sees nobody");
    for client in 9411..=9414 {
        forget(client);
    }
}

#[test]
fn a_session_answers_whoever_wrote_to_it_and_no_one_else() {
    join(9421, "/work/ana", Some("ana-9421"), &["ana-9421", "group:g9421"]);
    join(9422, "/work/shared", Some("service:agent:dev-9421"), &["service:agent:dev-9421", "group:g9421"]);
    assert!(send(9422, "ana-9421", "hi").is_err(), "it does not start with a person's session");
    assert!(send(9421, "shared-9422", "which branch?").is_ok());
    assert_eq!(send(9422, "ana-9421", "main"), Ok("ana-9421".into()));
    forget(9421);
    join(9421, "/work/ana", Some("ana-9421"), &["ana-9421", "group:g9421"]);
    assert!(send(9422, "ana-9421", "hi").is_err(), "the permission went with the session");
    for client in [9421, 9422] {
        super::super::inbox::forget_client(client);
        forget(client);
    }
}

#[test]
fn two_sessions_stop_after_a_number_of_messages_until_the_user_writes() {
    let mine: &[&str] = &["owner-b"];
    join(9431, "/work/a", Some("owner-b"), mine);
    join(9432, "/work/b", Some("owner-b"), mine);
    assert!(sent_within(9431, "b-9432", "1", 2).is_ok());
    assert!(sent_within(9432, "a-9431", "2", 2).is_ok());
    assert_eq!(sent_within(9431, "b-9432", "3", 2), Err(PeerError::TooMany { most: 2 }));
    leave(9432);
    join(9432, "/work/b", Some("owner-b"), mine);
    assert_eq!(sent_within(9432, "a-9431", "3", 2), Err(PeerError::TooMany { most: 2 }), "a new turn changes nothing");
    heard_from_user(9432);
    assert!(sent_within(9432, "a-9431", "3", 2).is_ok());
    for client in [9431, 9432] {
        super::super::inbox::forget_client(client);
        forget(client);
    }
}
