use std::sync::atomic::{AtomicBool, Ordering};

use agent_engine::fake::FakeEngine;
use app::{LocalServices, RequestId};

use super::*;

const SOON: Duration = Duration::from_secs(20);

struct Opened {
    line: Arc<Line>,
    ended: Arc<AtomicBool>,
}

fn opened() -> Opened {
    let services = LocalServices::with_engine(Arc::new(FakeEngine::new(Vec::new(), Vec::new())));
    let client = app::Client::builder().services(services).build().expect("client");
    let (wake, woken) = crossbeam_channel::bounded(1);
    let backend = client.backend(Arc::new(move || {
        let _ = wake.try_send(());
    }));
    let ended = Arc::new(AtomicBool::new(false));
    let told = Arc::clone(&ended);
    let places = (PathBuf::from("/work"), Vec::new(), Vec::new());
    let line = Line::open(("u-ana".into(), None, None), places, (backend.expect("backend"), woken), Box::new(|_, _, _| {}), move || {
        told.store(true, Ordering::SeqCst);
    });
    Opened { line: line.expect("line"), ended }
}

fn jobs(line: &Line, id: u64) {
    assert!(line.send(Envelope { id: RequestId(id), payload: ClientCommand::BackgroundJobs }));
}

async fn next(stream: &mut Stream) -> Option<Vec<(u64, String)>> {
    tokio::time::timeout(SOON, stream.next()).await.expect("in time")
}

#[tokio::test]
async fn what_the_backend_says_is_numbered_and_a_reconnect_gets_only_what_it_missed() {
    let opened = opened();
    let mut first = opened.line.follow(0);
    jobs(&opened.line, 1);
    let heard = next(&mut first).await.expect("events");
    assert_eq!(heard[0].0, 1);
    assert!(heard[0].1.contains("background"), "{heard:?}");
    drop(first);
    jobs(&opened.line, 2);
    let mut again = opened.line.follow(1);
    let heard = next(&mut again).await.expect("events");
    assert_eq!(heard.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [2]);
    let mut strange = opened.line.follow(99);
    assert_eq!(next(&mut strange).await, None, "a mark this line never gave ends the stream");
}

#[tokio::test]
async fn closing_ends_the_streams_and_forgets_the_line() {
    let opened = opened();
    let mut stream = opened.line.follow(0);
    opened.line.close();
    assert_eq!(next(&mut stream).await, None);
    assert!(!opened.line.send(Envelope { id: RequestId(1), payload: ClientCommand::BackgroundJobs }));
    let since = Instant::now();
    while !opened.ended.load(Ordering::SeqCst) {
        assert!(since.elapsed() < SOON, "the line ends by itself");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_line_is_found_only_by_its_owner() {
    let opened = opened();
    let lines = Lines::default();
    lines.add("l1", Arc::clone(&opened.line));
    assert!(lines.of("u-ana", "l1").is_some());
    assert!(lines.of("u-bia", "l1").is_none());
    assert_eq!((lines.held_by("u-ana"), lines.held_by("u-bia")), (1, 0));
    lines.forget("l1");
    assert!(lines.is_empty());
}

#[tokio::test]
async fn a_line_nobody_follows_is_abandoned_later_when_it_works_than_when_it_is_idle() {
    let opened = opened();
    assert!(!opened.line.abandoned());
    let past = |by: Duration| Instant::now().checked_sub(by).unwrap_or_else(Instant::now);
    opened.line.kept().alone_since = past(IDLE + TICK);
    assert!(opened.line.abandoned());
    opened.line.kept().running.insert(RunId::new());
    assert!(!opened.line.abandoned());
    let _stream = opened.line.follow(0);
    opened.line.kept().running.clear();
    opened.line.kept().alone_since = past(IDLE + TICK);
    assert!(!opened.line.abandoned(), "someone follows it");
}

#[tokio::test]
async fn a_call_to_the_computer_waits_for_its_answer_and_ends_with_the_line() {
    let opened = opened();
    let (call, answered) = opened.line.call("Read", &serde_json::json!({}));
    assert!(!opened.line.answered(call + 1, Value::Null), "only a call that waits takes an answer");
    assert!(opened.line.answered(call, serde_json::json!("one")));
    assert_eq!(answered.recv_timeout(SOON).ok(), Some(serde_json::json!("one")));
    assert!(!opened.line.answered(call, Value::Null), "and takes it once");
    let (_, cut) = opened.line.call("Read", &serde_json::json!({}));
    opened.line.close();
    assert!(cut.recv_timeout(SOON).is_err());
    let (_, late) = opened.line.call("Read", &serde_json::json!({}));
    assert!(late.recv_timeout(SOON).is_err(), "a closed line takes no call");
}
