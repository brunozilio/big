use domain::label::{SessionReads, Trust};

use super::*;
use crate::mcp::{close_session, find_session, open_session};
use crate::two_servers;

fn issue() -> Read {
    Read::new("issue", Trust::External, Some("internal".to_owned()))
}

fn exposures(place: &two_servers::Place) -> [Arc<dyn Exposure>; 2] {
    place.servers.clone().map(|store| Arc::new(StoredExposure(store)) as Arc<dyn Exposure>)
}

fn an_agent_session_moves_with_what_it_read(place: &two_servers::Place) {
    let [a, b] = exposures(place);
    let first = SessionReads::kept("agent:s", a);
    first.keep(issue());
    let second = SessionReads::kept("agent:s", b);
    assert_eq!(second.held(), [issue()], "the other server does not start empty");
    second.keep(Read::new("vault", Trust::System, None).exposed(true, false));
    assert_eq!(first.held().len(), 2);
}

fn an_mcp_session_opened_on_one_server_is_known_on_the_other(place: &two_servers::Place) {
    let [a, b] = exposures(place);
    a.open("mcp:s").expect("open");
    a.keep("mcp:s", &[issue()]).expect("kept");
    install_exposure(Some(b));
    assert_eq!(find_session("s"), Some(vec![issue()]));
    a.keep("mcp:s", &[Read::new("mail", Trust::External, None)]).expect("kept");
    assert_eq!(find_session("s").map(|reads| reads.len()), Some(2), "read on the other server meanwhile");
    assert_eq!(find_session("never"), None);
    a.close("mcp:s").expect("closed");
    assert_eq!(find_session("s"), None, "closed on the other server");
    open_session("t").expect("open");
    assert_eq!(a.held("mcp:t"), Ok(Some(Vec::new())));
    close_session("t");
    assert_eq!(a.held("mcp:t"), Ok(None));
}

fn the_calls_of_a_session_take_turns_across_servers(place: &two_servers::Place) {
    let [a, b] = exposures(place);
    let held = a.hold("mcp:s").expect("a");
    assert!(held.stands());
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let held = b.hold("mcp:s").expect("b");
            let _ = told.send(held.stands());
        });
        assert!(heard.recv_timeout(Duration::from_millis(400)).is_err(), "b waits for a");
        assert!(a.hold("mcp:other").is_ok_and(|other| other.stands()), "another session does not wait");
        drop(held);
        assert_eq!(heard.recv_timeout(Duration::from_secs(5)), Ok(true));
    });
}

const CASES: [fn(&two_servers::Place); 3] = [
    an_agent_session_moves_with_what_it_read,
    an_mcp_session_opened_on_one_server_is_known_on_the_other,
    the_calls_of_a_session_take_turns_across_servers,
];

#[test]
fn what_a_session_read_follows_it_on_a_shared_file() {
    for case in CASES {
        case(&two_servers::sqlite());
        install_exposure(None);
    }
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn what_a_session_read_follows_it_on_postgres() {
    for case in CASES {
        if let Some(place) = two_servers::postgres() {
            case(&place);
            install_exposure(None);
        }
    }
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn only_a_shared_database_keeps_what_sessions_read() {
    let Some(place) = two_servers::postgres() else { return };
    share(&two_servers::sqlite().servers[0]);
    assert!(domain::label::exposure().is_none());
    share(&place.servers[0]);
    assert!(domain::label::exposure().is_some());
    install_exposure(None);
}
