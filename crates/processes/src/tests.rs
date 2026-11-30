use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;

const ECHO: &str = r#"n=0
while IFS= read -r line; do
  case "$line" in *'"method"'*) ;; *) continue ;; esac
  method=${line#*\"method\":\"}; method=${method%%\"*}
  id=""
  case "$line" in *'"id":'*) id=${line#*\"id\":}; id=${id%%,*} ;; esac
  params=null
  case "$line" in *'"params":'*) params=${line#*\"params\":}; params=${params%\}} ;; esac
  case "$method" in
    echo) printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$params" ;;
    fail) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"no such thing"}}\n' "$id" ;;
    tell) n=$((n+1)); printf '{"jsonrpc":"2.0","method":"told","params":{"uri":"a","version":%s}}\n' "$n" ;;
    ask) printf '{"jsonrpc":"2.0","id":"s1","method":"config","params":{"items":[1,2,3]}}\n'
         IFS= read -r answer
         printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$answer" ;;
    die) echo "it broke down" >&2; exit 3 ;;
    slow) sleep 3; printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$params" ;;
    hello) printf '{"jsonrpc":"2.0","id":%s,"result":{"hi":%s}}\n' "$id" "$params" ;;
    bye) echo bye >> "$SAID"; printf '{"jsonrpc":"2.0","id":%s,"result":null}\n' "$id" ;;
    exit) echo exit >> "$SAID"; exit 0 ;;
  esac
done
"#;

const COUNTED: &str = r#"while IFS= read -r header; do
  header=$(printf '%s' "$header" | tr -d '\r')
  case "$header" in
    Content-Length:*) length=${header#Content-Length: } ;;
    "") body=$(dd bs=1 count="$length" 2>/dev/null)
        case "$body" in *'"id":'*) ;; *) continue ;; esac
        id=${body#*\"id\":}; id=${id%%,*}
        reply=$(printf '{"jsonrpc":"2.0","id":%s,"result":"seen"}' "$id")
        printf 'Content-Length: %s\r\n\r\n%s' "${#reply}" "$reply" ;;
  esac
done
"#;

struct Fake {
    dir: tempfile::TempDir,
}

impl Fake {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("echo.sh"), ECHO).expect("echo");
        std::fs::write(dir.path().join("counted.sh"), COUNTED).expect("counted");
        Self { dir }
    }

    fn said(&self) -> PathBuf {
        self.dir.path().join("said")
    }

    fn launch(&self, options: Value) -> Launch {
        let mut given = json!({
            "command": "/bin/sh",
            "args": [self.dir.path().join("echo.sh")],
            "env": { "SAID": self.said() },
            "cwd": self.dir.path(),
            "framing": "lines",
        });
        if let (Some(fields), Some(more)) = (given.as_object_mut(), options.as_object()) {
            fields.extend(more.clone());
        }
        Launch::read(&given).expect("launch")
    }
}

const WAIT: Duration = Duration::from_secs(10);

fn ready(pool: &Pool, key: &str, launch: &Launch) -> (Arc<Process>, bool, Vec<Value>) {
    let never = AtomicBool::new(false);
    match pool.open(key, launch, WAIT, &never).expect("opened") {
        Opened::Ready { process, started, opened } => (process, started, opened),
        Opened::Starting => panic!("still starting"),
    }
}

fn asked(process: &Process, method: &str, params: Value) -> Result<Reply, RequestError> {
    process.request(method, params, &AtomicBool::new(false), WAIT)
}

fn until(what: &str, met: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !met() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn requests_are_answered_by_their_own_id_and_errors_and_silence_say_so() {
    let fake = Fake::new();
    let pool = Pool::default();
    let (process, started, _) = ready(&pool, "echo", &fake.launch(json!({})));
    assert!(started);
    assert_eq!(asked(&process, "echo", json!({ "a": "ação" })), Ok(Reply::Result(json!({ "a": "ação" }))));
    let replies: Vec<Result<Reply, RequestError>> = std::thread::scope(|scope| {
        let each: Vec<_> = (0..8)
            .map(|n| {
                scope.spawn({
                    let process = &process;
                    move || asked(process, "echo", json!({ "n": n }))
                })
            })
            .collect();
        each.into_iter().map(|one| one.join().expect("joined")).collect()
    });
    for (n, reply) in replies.into_iter().enumerate() {
        assert_eq!(reply, Ok(Reply::Result(json!({ "n": n }))));
    }
    let refused = asked(&process, "fail", Value::Null);
    assert_eq!(refused, Ok(Reply::Error { code: Some(-32601), message: "no such thing".into() }));
    let quiet = process.request("nothing", Value::Null, &AtomicBool::new(false), Duration::from_millis(100));
    assert_eq!(quiet, Err(RequestError::Busy("echo did not answer in 0s".into())));
    let cancelled = process.request("nothing", Value::Null, &AtomicBool::new(true), WAIT);
    assert_eq!(cancelled, Err(RequestError::Failed("cancelled".into())));
    let (again, started, _) = ready(&pool, "echo", &fake.launch(json!({})));
    assert!(!started && Arc::ptr_eq(&process, &again), "the same key shares the process");
}

#[test]
fn notifications_are_kept_by_their_field_waited_for_and_forgotten() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({ "keep": [{ "method": "told", "by": "uri" }] }));
    let (process, _, _) = ready(&pool, "told", &launch);
    let never = AtomicBool::new(false);
    let matching =
        |least: f64| Matching { equal: vec![("uri".into(), json!("a"))], at_least: vec![("version".into(), least)] };
    assert_eq!(process.wait_for("told", &matching(1.0), Duration::from_millis(50), &never), None);
    process.notify("tell", Value::Null).expect("told");
    process.notify("tell", Value::Null).expect("told");
    let found = process.wait_for("told", &matching(2.0), WAIT, &never);
    assert_eq!(found, Some(json!({ "uri": "a", "version": 2 })));
    assert_eq!(process.kept("told"), [json!({ "uri": "a", "version": 2 })]);
    process.forget("told", &json!("a"));
    assert!(process.kept("told").is_empty());
    let unversioned = Matching { equal: vec![("uri".into(), json!("a"))], at_least: vec![("missing".into(), 9.0)] };
    process.notify("tell", Value::Null).expect("told");
    assert!(process.wait_for("told", &unversioned, WAIT, &never).is_some(), "a missing field passes");
}

#[test]
fn a_request_from_the_process_gets_the_declared_answer_one_per_item() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({ "answers": { "config": { "each": "items", "result": null } } }));
    let (process, _, _) = ready(&pool, "ask", &launch);
    let Ok(Reply::Result(answer)) = asked(&process, "ask", Value::Null) else { panic!("no answer") };
    assert_eq!(answer["result"], json!([null, null, null]));
    assert_eq!(answer["id"], "s1");
    let plain = fake.launch(json!({}));
    let (other, _, _) = ready(&pool, "ask-plain", &plain);
    let Ok(Reply::Result(answer)) = asked(&other, "ask", Value::Null) else { panic!("no answer") };
    assert_eq!(answer["result"], Value::Null, "an undeclared request is answered with null");
}

#[test]
fn a_process_that_dies_says_its_last_words_and_the_next_open_starts_it_again() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({}));
    let (process, _, _) = ready(&pool, "mortal", &launch);
    process.notify("die", Value::Null).expect("sent");
    until("it died", || !process.is_alive());
    let Err(RequestError::Failed(why)) = asked(&process, "echo", json!({})) else { panic!("it answered") };
    assert_eq!(why, "mortal stopped: it broke down");
    assert!(process.notify("echo", Value::Null).is_err());
    assert_eq!(pool.status("mortal"), Status::Absent);
    let (again, started, _) = ready(&pool, "mortal", &launch);
    assert!(started && !Arc::ptr_eq(&process, &again));
    assert_eq!(asked(&again, "echo", json!(1)), Ok(Reply::Result(json!(1))));
}

#[test]
fn the_opening_runs_before_anyone_gets_the_process_and_the_closing_when_it_stops() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({
        "opening": [{ "method": "hello", "params": { "from": "me" } }, { "method": "tell", "notify": true }],
        "closing": [{ "method": "bye" }, { "method": "exit", "notify": true }],
        "keep": [{ "method": "told", "by": "uri" }]
    }));
    let (process, _, opened) = ready(&pool, "polite", &launch);
    assert_eq!(opened, [json!({ "hi": { "from": "me" } })]);
    let never = AtomicBool::new(false);
    assert!(process.wait_for("told", &Matching::default(), WAIT, &never).is_some());
    drop(process);
    pool.stop("polite");
    assert_eq!(pool.status("polite"), Status::Absent);
    until("it said goodbye", || std::fs::read_to_string(fake.said()).is_ok_and(|said| said == "bye\nexit\n"));
}

#[test]
fn an_idle_process_is_stopped_by_the_sweep_but_not_while_someone_holds_it() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({ "idleSeconds": 0, "closing": [{ "method": "exit", "notify": true }] }));
    let (process, _, _) = ready(&pool, "idle", &launch);
    pool.sweep(Instant::now());
    assert_eq!(pool.status("idle"), Status::Running, "held");
    drop(process);
    pool.sweep(Instant::now());
    assert_eq!(pool.status("idle"), Status::Absent);
    until("it was told to exit", || std::fs::read_to_string(fake.said()).is_ok_and(|said| said == "exit\n"));
}

#[test]
fn a_process_in_use_is_not_stopped_for_idleness_and_its_idle_time_counts_from_the_last_use() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({ "idleSeconds": 1 }));
    drop(ready(&pool, "slow", &launch));
    let lease = pool.lease("slow").expect("leased");
    let streaming = std::thread::spawn(move || {
        lease.touch();
        lease.request("slow", json!({ "long": true }), &AtomicBool::new(false), WAIT)
    });
    std::thread::sleep(Duration::from_millis(1200));
    pool.sweep(Instant::now());
    assert_eq!(pool.status("slow"), Status::Running, "a request still in flight keeps it");
    pool.sweep(Instant::now() + Duration::from_secs(3600));
    assert_eq!(pool.status("slow"), Status::Running, "however long it lasts");
    let answered = streaming.join().expect("stream");
    assert_eq!(answered, Ok(Reply::Result(json!({ "long": true }))));
    pool.sweep(Instant::now());
    assert_eq!(pool.status("slow"), Status::Running, "the idle time starts when the last use ends");
    pool.sweep(Instant::now() + Duration::from_secs(2));
    assert_eq!(pool.status("slow"), Status::Absent);
}

#[test]
fn a_process_is_leased_by_the_port_it_listens_on() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = Launch::read(&json!({
        "command": "/bin/sh", "args": ["-c", "sleep 30"], "cwd": fake.dir.path(), "port": true, "idleSeconds": 0
    }))
    .expect("launch");
    let (process, _, _) = ready(&pool, "served", &launch);
    let port = process.port().expect("a port");
    drop(process);
    let lease = pool.lease_port(port).expect("found by its port");
    assert_eq!(lease.key(), "served");
    assert!(pool.lease_port(port.wrapping_add(1)).is_none());
    pool.sweep(Instant::now() + Duration::from_secs(60));
    assert_eq!(pool.status("served"), Status::Running, "a stream to its port keeps it");
    drop(lease);
    let lease = lease_url(&format!("http://127.0.0.1:{port}/v1")).expect("found by its address in any pool");
    assert!(lease_url(&format!("http://example.test:{port}/v1")).is_none(), "only this machine");
    drop(lease);
    pool.sweep(Instant::now() + Duration::from_secs(60));
    assert_eq!(pool.status("served"), Status::Absent);
}

#[test]
fn a_process_in_use_still_ends_when_it_is_stopped_outright() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({}));
    for stop in [Pool::stop_all as fn(&Pool), |pool| pool.stop("used")] {
        drop(ready(&pool, "used", &launch));
        let lease = pool.lease("used").expect("leased");
        stop(&pool);
        assert!(!lease.is_alive(), "nothing outlives an explicit stop");
        assert_eq!(pool.status("used"), Status::Absent);
    }
}

fn served(fake: &Fake) -> Launch {
    Launch::read(&json!({
        "command": "/bin/sh", "args": ["-c", "sleep 30"], "cwd": fake.dir.path(), "port": true
    }))
    .expect("launch")
}

#[test]
fn a_process_in_use_is_not_stopped_by_who_only_wants_the_unused_ones() {
    let fake = Fake::new();
    let pool = Arc::new(Pool::default());
    let never = AtomicBool::new(false);
    drop(ready(&pool, "used", &served(&fake)));
    let lease = pool.lease("used").expect("leased");
    assert!(!pool.stop_unused("used", Duration::ZERO, Duration::from_millis(100), &never), "still in use");
    assert!(lease.is_alive());
    let ending = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(lease);
    });
    assert!(pool.stop_unused("used", Duration::ZERO, WAIT, &never), "it waits for the use to end");
    ending.join().expect("ended");
    assert_eq!(pool.status("used"), Status::Absent);
    assert!(pool.stop_unused("absent", Duration::ZERO, Duration::ZERO, &never), "nothing to stop");

    drop(ready(&pool, "fresh", &served(&fake)));
    assert!(!pool.stop_unused("fresh", Duration::from_secs(60), Duration::ZERO, &never), "just asked for");
    let stopped = AtomicBool::new(true);
    assert!(!pool.stop_unused("fresh", Duration::from_secs(60), WAIT, &stopped), "a cancelled wait ends at once");
    assert_eq!(pool.status("fresh"), Status::Running);
}

#[test]
fn processes_are_listed_and_found_by_port_only_under_the_prefix_asked() {
    let fake = Fake::new();
    let pool = Pool::default();
    let (process, ..) = ready(&pool, "a\u{0}one", &served(&fake));
    let port = process.port().expect("port");
    drop(process);
    drop(ready(&pool, "b\u{0}two", &served(&fake)));
    let mine = listed_processes(&pool, &["a\u{0}"]);
    assert_eq!((mine[0]["key"].as_str(), mine[0]["state"].as_str(), mine[0]["busy"].as_bool()), (Some("one"), Some("running"), Some(false)));
    assert_eq!((mine[0]["port"].as_u64(), mine.as_array().map(Vec::len)), (Some(u64::from(port)), Some(1)), "{mine}");
    let lease = pool.lease_port_under("a\u{0}", port).expect("its own port");
    assert_eq!(listed_processes(&pool, &["a\u{0}"])[0]["busy"], true);
    drop(lease);
    assert!(pool.lease_port_under("b\u{0}", port).is_none(), "another's port");
    let never = AtomicBool::new(false);
    let stopping = Stopping { keys: &["a\u{0}one"], most: WAIT, stop: &never };
    assert_eq!(stop_call(&pool, &json!({ "unusedMs": 3_600_000 }), &stopping), json!(false));
    assert_eq!(stop_call(&pool, &json!({ "unusedMs": 0 }), &stopping), json!(true));
    assert!(pool.lease_port_under("a\u{0}", port).is_none(), "stopped");
    assert_eq!(stop_call(&pool, &json!({}), &stopping), json!(true));
}

#[test]
fn a_start_that_fails_is_not_tried_again_right_away() {
    let fake = Fake::new();
    let pool = Pool::default();
    let missing = fake.launch(json!({ "command": "no-such-program-here", "retrySeconds": 1 }));
    let never = AtomicBool::new(false);
    let failed = pool.open("missing", &missing, WAIT, &never).expect_err("failed");
    assert_eq!(failed, "no-such-program-here could not start: it is not on PATH");
    assert_eq!(pool.status("missing"), Status::Failed);
    assert_eq!(pool.open("missing", &missing, WAIT, &never).expect_err("too soon"), failed);
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(pool.status("missing"), Status::Absent);
    let refusing = fake.launch(json!({ "opening": [{ "method": "fail" }] }));
    let refused = pool.open("refusing", &refusing, WAIT, &never).expect_err("refused");
    assert_eq!(refused, "refusing refused fail: no such thing");
    let owned = pool.open("owner\u{0}refusing", &refusing, WAIT, &never).expect_err("refused");
    assert_eq!(owned, refused, "a message says the key without its owner");
}

#[test]
fn a_caller_that_cannot_wait_leaves_the_start_going_on() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({ "opening": [{ "method": "hello" }] }));
    let never = AtomicBool::new(false);
    let first = pool.open("warm", &launch, Duration::ZERO, &never).expect("starting");
    assert!(matches!(first, Opened::Starting));
    until("it started", || pool.status("warm") == Status::Running);
    let (process, started, opened) = ready(&pool, "warm", &launch);
    assert!(!started && opened == [json!({ "hi": null })]);
    assert!(pool.lease("warm").is_some_and(|got| Arc::ptr_eq(got.process(), &process)));
    assert!(pool.lease("cold").is_none());
}

#[test]
fn a_process_keeps_what_its_caller_stores_and_counts_for_it() {
    let fake = Fake::new();
    let pool = Pool::default();
    let (process, _, _) = ready(&pool, "memo", &fake.launch(json!({})));
    assert_eq!(process.state(), Value::Null);
    process.set_state(json!({ "open": ["a"] }));
    assert_eq!(process.state(), json!({ "open": ["a"] }));
    assert_eq!((process.next("a"), process.next("a"), process.next("b")), (1, 2, 1));
}

#[test]
fn messages_can_be_framed_by_their_length() {
    let fake = Fake::new();
    let pool = Pool::default();
    let launch = fake.launch(json!({
        "args": [fake.dir.path().join("counted.sh")], "framing": "content-length",
        "opening": [{ "method": "initialize", "params": { "root": "é" } }, { "method": "initialized", "notify": true }]
    }));
    let (process, _, opened) = ready(&pool, "counted", &launch);
    assert_eq!(opened, [json!("seen")]);
    assert_eq!(asked(&process, "anything", json!({ "x": 1 })), Ok(Reply::Result(json!("seen"))));
}

#[test]
fn a_raw_process_gets_a_free_port_and_takes_no_messages() {
    let fake = Fake::new();
    let pool = Pool::default();
    let out = fake.dir.path().join("port");
    let launch = Launch::read(&json!({
        "command": "/bin/sh", "args": ["-c", format!("echo {{port}} > '{}'; sleep 30", out.display())],
        "cwd": fake.dir.path(), "port": true
    }))
    .expect("launch");
    let (process, _, _) = ready(&pool, "raw", &launch);
    let port = process.port().expect("a port");
    until("it wrote its port", || std::fs::read_to_string(&out).is_ok_and(|said| said.trim() == port.to_string()));
    assert_eq!(asked(&process, "echo", json!({})), Err(RequestError::Failed("raw takes no messages".into())));
    assert!(which("sh").is_some() && which("/bin/sh") == Some(Path::new("/bin/sh").to_path_buf()));
    assert_eq!(which("no-such-program-here"), None);
    drop(process);
    pool.stop_all();
    assert_eq!(pool.status("raw"), Status::Absent);
}

fn cooling(fake: &Fake, cools: bool) -> Launch {
    Launch { cools_under_pressure: cools, ..served(fake) }
}

#[test]
fn short_memory_stops_the_longest_unused_process_that_may_cool_and_never_one_in_use() {
    use platform::memory::Pressure;
    let fake = Fake::new();
    let pool = Pool::default();
    drop(ready(&pool, "older", &cooling(&fake, true)));
    std::thread::sleep(Duration::from_millis(30));
    drop(ready(&pool, "newer", &cooling(&fake, true)));
    drop(ready(&pool, "stays", &cooling(&fake, false)));
    let after = |seconds: u64| Instant::now() + Duration::from_secs(seconds);
    assert_eq!(pool.cool(Pressure::Normal, after(3600)), None, "nothing is short");
    assert_eq!(pool.cool(Pressure::Warning, after(30)), None, "used a moment ago");
    let lease = pool.lease("older").expect("leased");
    assert_eq!(pool.cool(Pressure::Critical, after(3600)).as_deref(), Some("newer"), "the other one answers");
    assert_eq!(pool.status("newer"), Status::Absent);
    assert_eq!(pool.cool(Pressure::Critical, after(3600)), None);
    assert!(lease.is_alive());
    drop(lease);
    assert_eq!(pool.cool(Pressure::Critical, after(10)).as_deref(), Some("older"), "at worst a shorter rest is enough");
    assert_eq!((pool.status("older"), pool.status("stays")), (Status::Absent, Status::Running));
}
