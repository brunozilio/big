use std::sync::Arc;
use std::sync::Mutex;
use std::time::Instant;

use super::super::install::{Installs, State, Wanted};
use super::*;
use sha2::{Digest, Sha256};
use std::sync::atomic::Ordering;

fn sum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn gzip(content: &[u8]) -> Vec<u8> {
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    io::Write::write_all(&mut gzip, content).expect("gzip");
    gzip.finish().expect("gzip")
}

fn zip_of(name: &str, content: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    zip.start_file(name, zip::write::SimpleFileOptions::default()).expect("entry");
    io::Write::write_all(&mut zip, content).expect("zip");
    zip.finish().expect("zip").into_inner()
}

#[derive(Clone, Default)]
struct Served {
    bytes: Vec<u8>,
    asked: Arc<Mutex<usize>>,
    stalls: bool,
    crashes: bool,
    refuses_after: Option<usize>,
    headers: Arc<Mutex<Vec<(String, String)>>>,
}

struct Forever;

impl io::Read for Forever {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        std::thread::sleep(Duration::from_millis(5));
        Err(io::Error::new(io::ErrorKind::TimedOut, "waiting"))
    }
}

impl Fetch for Served {
    fn get(&self, _: &str, headers: &[(String, String)]) -> Result<(u16, Box<dyn io::Read + Send>), String> {
        *self.asked.lock().expect("asked") += 1;
        self.headers.lock().expect("headers").extend(headers.iter().cloned());
        assert!(!self.crashes, "the fetch crashed");
        if self.refuses_after.is_some_and(|served| *self.asked.lock().expect("asked") > served) {
            return Ok((403, Box::new(io::empty())));
        }
        if self.stalls {
            return Ok((200, Box::new(Forever)));
        }
        Ok((200, Box::new(io::Cursor::new(self.bytes.clone()))))
    }
}

#[test]
fn a_gzip_or_a_plain_body_is_the_program_and_a_zip_unpacks_into_the_folder() {
    let staging = tempfile::tempdir().expect("staging");
    let kept = tempfile::tempdir().expect("kept");
    let whole = kept.path().join("whole");
    let program = staging.path().join("tool");
    std::fs::write(&whole, gzip(b"#!bin")).expect("whole");
    unpack(&whole, Archive::Gzip, staging.path(), &program).expect("gunzip");
    assert_eq!(std::fs::read(&program).expect("program"), b"#!bin");
    std::fs::write(&whole, b"plain").expect("whole");
    unpack(&whole, Archive::None, staging.path(), &program).expect("plain");
    assert_eq!(std::fs::read(&program).expect("program"), b"plain");
    std::fs::remove_file(&whole).expect("apart from the program");
    std::fs::write(&whole, zip_of("tool_1/bin/tool", b"elf")).expect("whole");
    unpack(&whole, Archive::Zip, staging.path(), &program).expect("unzip");
    assert_eq!(std::fs::read(staging.path().join("tool_1/bin/tool")).expect("program"), b"elf");
    std::fs::write(&whole, b"not a zip").expect("whole");
    assert!(unpack(&whole, Archive::Zip, staging.path(), &program).is_err());
}

#[test]
fn an_install_lands_whole_or_not_at_all_and_one_finished_first_is_kept() {
    let data = tempfile::tempdir().expect("data");
    let home = data.path().join("tool");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::write(home.join("old"), "").expect("old");
    let broken = settle(&home, Path::new("new"), |staging| {
        std::fs::write(staging.join("half"), "").map_err(|e| e.to_string())?;
        Err("exit status 1".into())
    });
    assert_eq!(broken, Err("exit status 1".into()));
    assert!(home.join("old").is_file());
    assert_eq!(std::fs::read_dir(data.path()).expect("list").count(), 1);
    settle(&home, Path::new("new"), |staging| std::fs::write(staging.join("new"), "").map_err(|e| e.to_string()))
        .expect("settled");
    assert!(home.join("new").is_file() && !home.join("old").exists());
    settle(&home, Path::new("new"), |staging| {
        std::fs::write(home.join("new"), "theirs").map_err(|e| e.to_string())?;
        std::fs::write(staging.join("new"), "ours").map_err(|e| e.to_string())
    })
    .expect("already installed");
    assert_eq!(std::fs::read_to_string(home.join("new")).expect("program"), "theirs");
    assert_eq!(std::fs::read_dir(data.path()).expect("list").count(), 1);
}

#[cfg(unix)]
#[test]
fn an_install_command_ends_when_its_caller_stops_and_a_failed_one_says_its_last_lines() {
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        stopping.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    let mut slow = platform::command("/bin/sh");
    assert_eq!(run(slow.args(["-c", "sleep 60"]), &stop), Err("it was stopped".into()));
    assert!(started.elapsed() < Duration::from_secs(30), "it ran on for {:?}", started.elapsed());
    assert_eq!(last_lines("a\n\nb\nc\n  \nd\ne\nf\n"), "b\nc\nd\ne\nf");
}

fn wanted() -> Wanted<'static> {
    Wanted { plugin: "tools", name: "tool", program: "bin/tool" }
}

fn served(bytes: &[u8]) -> Served {
    Served { bytes: bytes.to_vec(), ..Served::default() }
}

fn download(bytes: &[u8]) -> Vec<Step> {
    vec![fetched(bytes, None, None)]
}

fn fetched(bytes: &[u8], to: Option<&str>, size: Option<u64>) -> Step {
    Step::Download {
        url: "https://example.test/tool".into(),
        sha256: sum(bytes),
        archive: Archive::None,
        to: to.map(str::to_owned),
        headers: vec![("authorization".into(), "Bearer t".into())],
        bytes: size,
    }
}

const WAIT: Duration = Duration::from_secs(10);

#[test]
fn an_install_runs_once_only_when_approved_and_then_reads_as_installed() {
    let data = tempfile::tempdir().expect("data");
    let fetch = served(b"program");
    let installs = Installs::new(data.path().into(), Arc::new(fetch.clone()));
    let never = AtomicBool::new(false);
    assert_eq!(installs.status(&wanted()).expect("status").state, State::Absent);
    let refused = installs.run(&wanted(), download(b"program"), false, WAIT, &never).expect_err("not approved");
    assert!(refused.contains("not approved"), "{refused}");
    let done = installs.run(&wanted(), download(b"program"), true, WAIT, &never).expect("installed");
    assert_eq!(done.state, State::Installed);
    assert_eq!(done.program, data.path().join("tools/tool/bin/tool"));
    assert_eq!(std::fs::read(&done.program).expect("program"), b"program");
    assert_eq!(
        installs.run(&wanted(), download(b"program"), false, WAIT, &never).expect("again").state,
        State::Installed
    );
    assert_eq!(*fetch.asked.lock().expect("asked"), 1);
    assert!(installs.exists("tools", "tool/bin/tool") && !installs.exists("tools", "../x"));
    let escaping = Wanted { program: "../../bin/sh", ..wanted() };
    assert!(installs.status(&escaping).is_err());
    assert!(installs.status(&Wanted { plugin: "../x", ..wanted() }).is_err());
    assert!(installs.folder("tools").expect("folder").is_dir());
}

#[test]
fn a_failed_install_is_tried_again_after_a_short_while_and_a_crash_fails_it() {
    let data = tempfile::tempdir().expect("data");
    let fetch = served(b"other");
    let retry = Duration::from_millis(300);
    let installs = Installs::new(data.path().into(), Arc::new(fetch.clone())).retrying_after(retry);
    let never = AtomicBool::new(false);
    let failed = installs.run(&wanted(), download(b"program"), true, WAIT, &never).expect("ran").state;
    assert!(
        matches!(&failed, State::Failed(why) if why.contains("Could not install tool") && why.contains("checksum")),
        "{failed:?}"
    );
    assert!(matches!(installs.status(&wanted()).expect("status").state, State::Failed(_)));
    assert!(matches!(
        installs.run(&wanted(), download(b"program"), true, WAIT, &never).expect("ran").state,
        State::Failed(_)
    ));
    assert_eq!(*fetch.asked.lock().expect("asked"), 1, "not again so soon");
    std::thread::sleep(retry + Duration::from_millis(50));
    assert_eq!(installs.status(&wanted()).expect("status").state, State::Absent);
    let _ = installs.run(&wanted(), download(b"program"), true, WAIT, &never);
    assert_eq!(*fetch.asked.lock().expect("asked"), 2);
    let crashing = Installs::new(data.path().join("c"), Arc::new(Served { crashes: true, ..Served::default() }));
    let crashed = crashing.run(&wanted(), download(b"x"), true, WAIT, &never).expect("ran").state;
    assert!(matches!(&crashed, State::Failed(why) if why.contains("crashed")), "{crashed:?}");
}

#[test]
fn an_install_ends_when_its_only_waiter_stops_and_the_next_call_starts_it_again() {
    let data = tempfile::tempdir().expect("data");
    let fetch = Served { stalls: true, ..Served::default() };
    let installs = Arc::new(Installs::new(data.path().into(), Arc::new(fetch.clone())));
    let never = AtomicBool::new(false);
    let started = installs.run(&wanted(), download(b"x"), true, Duration::ZERO, &never).expect("started");
    assert_eq!(started.state, State::Installing);
    assert!(installs.running("tools", "tool"));
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        stopping.store(true, Ordering::Relaxed);
    });
    let stopped = installs.run(&wanted(), download(b"x"), false, WAIT, &stop).expect("waited").state;
    assert_eq!(stopped, State::Failed("Stopped while tool was installing.".into()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while installs.running("tools", "tool") || installs.status(&wanted()).expect("status").state != State::Absent {
        assert!(Instant::now() < deadline, "the stopped install is never forgotten");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(unix)]
#[test]
fn a_command_step_runs_in_the_staging_folder_it_is_told_about() {
    let data = tempfile::tempdir().expect("data");
    let installs = Installs::new(data.path().into(), Arc::new(Served::default()));
    let steps = vec![Step::Run {
        command: "sh".into(),
        args: vec!["-c".into(), "mkdir -p \"$TO/bin\" && printf ok > \"$TO/bin/tool\"".into()],
        env: [("TO".to_owned(), "{dir}".to_owned())].into(),
    }];
    let never = AtomicBool::new(false);
    let done = installs.run(&wanted(), steps, true, WAIT, &never).expect("ran");
    assert_eq!(done.state, State::Installed);
    assert_eq!(std::fs::read_to_string(&done.program).expect("program"), "ok");
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(std::fs::metadata(&done.program).expect("meta").permissions().mode() & 0o111, 0);
    let missing = vec![Step::Run { command: "no-such-tool-anywhere".into(), args: vec![], env: Default::default() }];
    let other = Wanted { name: "other", ..wanted() };
    let failed = installs.run(&other, missing, true, WAIT, &never).expect("ran").state;
    assert!(matches!(&failed, State::Failed(why) if why.contains("`no-such-tool-anywhere` on PATH")), "{failed:?}");
}

#[test]
fn downloads_land_where_they_are_told_with_their_headers_and_count_what_arrived() {
    let data = tempfile::tempdir().expect("data");
    let fetch = served(b"weights");
    let installs = Installs::new(data.path().into(), Arc::new(fetch.clone()));
    let never = AtomicBool::new(false);
    let wanted = Wanted { plugin: "models", name: "big-one", program: "part-1.bin" };
    let steps = vec![fetched(b"weights", Some("part-1.bin"), Some(7)), fetched(b"weights", Some("more/part-2.bin"), Some(7))];
    let done = installs.run(&wanted, steps, true, WAIT, &never).expect("installed");
    assert_eq!((done.state, done.received, done.total), (State::Installed, 14, Some(14)));
    assert_eq!(std::fs::read(data.path().join("models/big-one/more/part-2.bin")).expect("second"), b"weights");
    assert_eq!(fetch.headers.lock().expect("headers")[0], ("authorization".to_owned(), "Bearer t".to_owned()));
    let escaping = vec![fetched(b"weights", Some("../out.bin"), None)];
    let other = Wanted { plugin: "models", name: "other", program: "x.bin" };
    let refused = installs.run(&other, escaping, true, WAIT, &never).expect("ran");
    assert!(matches!(refused.state, State::Failed(ref why) if why.contains("not a path inside")), "{refused:?}");
}

#[test]
fn a_plugin_lists_its_installs_with_their_files_and_removes_one() {
    let data = tempfile::tempdir().expect("data");
    let installs = Installs::new(data.path().into(), Arc::new(served(b"weights")));
    let never = AtomicBool::new(false);
    let wanted = Wanted { plugin: "models", name: "small", program: "model.bin" };
    installs.run(&wanted, vec![fetched(b"weights", None, None)], true, WAIT, &never).expect("installed");
    std::fs::create_dir_all(data.path().join("models/.small.partial-1")).expect("staging");
    let listed = installs.list("models").expect("list");
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((listed[0].name.as_str(), &listed[0].state), ("small", &State::Installed));
    assert_eq!(listed[0].files, vec![("model.bin".to_owned(), 7)]);
    installs.remove("models", "small").expect("removed");
    assert!(installs.list("models").expect("list").is_empty());
    assert!(installs.remove("models", "../x").is_err());
    assert!(installs.remove("models", "gone").is_ok());
}

#[test]
fn every_layer_installs_lists_and_removes_through_one_call_with_its_own_consent() {
    let data = tempfile::tempdir().expect("data");
    let installs = Installs::new(data.path().into(), Arc::new(served(b"weights")));
    let never = AtomicBool::new(false);
    let allowed = Mutex::new(None);
    let consent = |change: crate::Change, name: &str| {
        name == "small" && allowed.lock().is_ok_and(|allowed| *allowed == Some(change))
    };
    let asked = crate::Asked { plugin: "models", consent: &consent, wait: WAIT, stop: &never };
    let download = serde_json::json!({ "download": {
        "url": "https://example.test/w", "sha256": sum(b"weights"), "archive": "none", "bytes": 7
    }});
    let run = serde_json::json!({ "name": "small", "program": "model.bin", "steps": [download] });
    let refused = crate::install_call(&installs, "run", &run, &asked).expect_err("not approved");
    assert!(refused.contains("not approved"), "{refused}");
    *allowed.lock().expect("allowed") = Some(crate::Change::Install);
    let ran = crate::install_call(&installs, "run", &run, &asked).expect("ran");
    assert_eq!((ran["state"].as_str(), ran["received"].as_u64(), ran["total"].as_u64()), (Some("installed"), Some(7), Some(7)));
    let listed = crate::install_call(&installs, "list", &serde_json::Value::Null, &asked).expect("listed");
    assert_eq!(listed[0]["name"], "small");
    assert_eq!(listed[0]["files"][0], serde_json::json!({ "path": "model.bin", "bytes": 7 }));
    let folder = crate::install_call(&installs, "folder", &serde_json::Value::Null, &asked).expect("folder");
    assert_eq!(folder.as_str().map(std::path::PathBuf::from), Some(data.path().join("models")));
    let remove = serde_json::json!({ "name": "small" });
    let kept = crate::install_call(&installs, "remove", &remove, &asked).expect_err("removing is asked apart");
    assert!(kept.contains("not approved") && data.path().join("models/small").exists(), "{kept}");
    *allowed.lock().expect("allowed") = Some(crate::Change::Remove);
    crate::install_call(&installs, "remove", &remove, &asked).expect("removed");
    assert!(!data.path().join("models/small").exists());
    assert_eq!(crate::which_asked(&serde_json::json!({ "command": "sh" })), crate::which_asked(&serde_json::json!("sh")));
    assert!(crate::which_asked(&serde_json::json!({ "command": "sh" })).is_string());
}

#[test]
fn a_failed_install_keeps_what_arrived_says_why_and_continues_when_asked_again() {
    let data = tempfile::tempdir().expect("data");
    let never = AtomicBool::new(false);
    let steps = || vec![fetched(b"first", Some("bin/tool"), Some(5)), fetched(b"second", Some("second"), Some(6))];
    let refusing = Served { bytes: b"first".to_vec(), refuses_after: Some(1), ..Served::default() };
    let installs = Installs::new(data.path().into(), Arc::new(refusing));
    let failed = installs.run(&wanted(), steps(), true, WAIT, &never).expect("ran").state;
    assert!(matches!(&failed, State::Failed(why) if why.contains("answered 403")), "{failed:?}");
    let later = Installs::new(data.path().into(), Arc::new(served(b"second")));
    let listed = later.list("tools").expect("list");
    assert_eq!((listed[0].name.as_str(), listed[0].received, listed[0].total), ("tool", 5, Some(11)));
    assert!(matches!(&listed[0].state, State::Paused(Some(why)) if why.contains("answered 403")), "{listed:?}");
    assert_eq!(later.status(&wanted()).expect("status").state, State::Absent);
    let done = later.run(&wanted(), steps(), true, WAIT, &never).expect("ran");
    assert_eq!((done.state, done.received), (State::Installed, 11));
    let names: Vec<_> = std::fs::read_dir(data.path().join("tools")).expect("list").flatten().map(|e| e.file_name()).collect();
    assert_eq!(names, ["tool"], "nothing is left beside the install");
}

#[test]
fn an_install_another_program_runs_reads_as_installing_and_removing_a_paused_one_discards_it() {
    let data = tempfile::tempdir().expect("data");
    let home = data.path().join("tools/tool");
    let kept = crate::keep::folder(&home);
    let held = crate::keep::Held::take(&kept, Some(9)).expect("held");
    std::fs::write(kept.join("abc"), b"1234").expect("partial");
    let installs = Installs::new(data.path().into(), Arc::new(served(b"x")));
    let listed = installs.list("tools").expect("list");
    assert_eq!((&listed[0].state, listed[0].received, listed[0].total), (&State::Installing, 4, Some(9)));
    let never = AtomicBool::new(false);
    let taken = installs.run(&wanted(), download(b"x"), true, WAIT, &never).expect("ran").state;
    assert!(matches!(&taken, State::Failed(why) if why.contains("another program")), "{taken:?}");
    held.ended(None);
    installs.again("tools", "tool");
    assert_eq!(installs.list("tools").expect("list")[0].state, State::Paused(None));
    installs.remove("tools", "tool").expect("removed");
    assert!(installs.list("tools").expect("list").is_empty() && !kept.exists());
}

#[cfg(unix)]
#[test]
fn what_a_plugin_keeps_in_private_is_closed_to_others_and_leaves_with_its_install() {
    use std::os::unix::fs::PermissionsExt;
    let data = tempfile::tempdir().expect("data");
    let installs = Installs::new(data.path().into(), Arc::new(served(b"x")));
    let folder = installs.private("models", "small").expect("private");
    let mode = |at: &Path| std::fs::metadata(at).expect("meta").permissions().mode() & 0o777;
    assert_eq!((mode(&folder), mode(&data.path().join(".private"))), (0o700, 0o700));
    std::fs::write(folder.join("context"), "said").expect("kept");
    assert!(installs.list("models").expect("list").is_empty(), "it is not an install");
    assert!(installs.private("models", "../x").is_err() && installs.folder(".private").is_err());
    installs.remove("models", "small").expect("removed");
    assert!(!folder.exists());
}
