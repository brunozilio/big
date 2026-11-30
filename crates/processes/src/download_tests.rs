use std::collections::VecDeque;
use std::sync::Mutex;

use super::*;

const PACED: Pace =
    Pace { attempts: 3, first: Duration::from_millis(1), most: Duration::from_millis(2), quiet: Duration::from_millis(5) };

struct Cut(Vec<u8>);

impl Read for Cut {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.0.is_empty() {
            return Err(io::Error::new(io::ErrorKind::ConnectionReset, "the connection was reset"));
        }
        let read = self.0.len().min(buf.len());
        buf[..read].copy_from_slice(&self.0[..read]);
        self.0.drain(..read);
        Ok(read)
    }
}

enum Answer {
    Whole(u16, &'static [u8]),
    CutAfter(u16, &'static [u8]),
    Unreached,
}

#[derive(Default)]
struct Server {
    answers: Mutex<VecDeque<Answer>>,
    ranges: Mutex<Vec<Option<String>>>,
}

impl Server {
    fn of(answers: impl IntoIterator<Item = Answer>) -> Self {
        Self { answers: Mutex::new(answers.into_iter().collect()), ranges: Mutex::default() }
    }

    fn ranges(&self) -> Vec<Option<String>> {
        self.ranges.lock().expect("ranges").clone()
    }
}

impl Fetch for Server {
    fn get(&self, _: &str, headers: &[(String, String)]) -> Result<(u16, Box<dyn Read + Send>), String> {
        let range = headers.iter().find(|(name, _)| name == "range").map(|(_, value)| value.clone());
        self.ranges.lock().expect("ranges").push(range);
        match self.answers.lock().expect("answers").pop_front().expect("one more request than expected") {
            Answer::Whole(status, bytes) => Ok((status, Box::new(bytes))),
            Answer::CutAfter(status, bytes) => Ok((status, Box::new(Cut(bytes.to_vec())))),
            Answer::Unreached => Err("no route to host".into()),
        }
    }
}

fn sum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

struct Run {
    folder: tempfile::TempDir,
    stop: AtomicBool,
    received: AtomicU64,
}

impl Run {
    fn new() -> Self {
        Self { folder: tempfile::tempdir().expect("folder"), stop: AtomicBool::new(false), received: AtomicU64::new(0) }
    }

    fn download(&self, server: &Server, sha256: &str, bytes: Option<u64>) -> Result<Vec<u8>, String> {
        self.received.store(0, Ordering::Relaxed);
        let watched = Watched { stop: &self.stop, received: &self.received, kept: self.folder.path(), pace: PACED };
        let asked = Asked { url: "https://example.test/w?sig=secret", sha256, headers: &[], bytes };
        whole(server, &asked, &watched).map(|path| std::fs::read(path).expect("downloaded"))
    }

    fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }
}

#[test]
fn a_cut_download_continues_from_where_it_stopped() {
    let run = Run::new();
    let server = Server::of([Answer::CutAfter(200, b"abc"), Answer::Unreached, Answer::CutAfter(206, b"de"), Answer::Whole(206, b"f")]);
    assert_eq!(run.download(&server, &sum(b"abcdef"), Some(6)).expect("whole"), b"abcdef");
    let ranges = [None, Some("bytes=3-".to_owned()), Some("bytes=3-".to_owned()), Some("bytes=5-".to_owned())];
    assert_eq!(server.ranges(), ranges);
    assert_eq!(run.received(), 6);
}

#[test]
fn a_body_that_ends_early_without_an_error_is_cut_too() {
    let run = Run::new();
    let server = Server::of([Answer::Whole(200, b"abc"), Answer::Whole(206, b"def")]);
    assert_eq!(run.download(&server, &sum(b"abcdef"), Some(6)).expect("whole"), b"abcdef");
}

#[test]
fn what_arrived_is_kept_after_giving_up_and_a_whole_file_is_not_asked_for_again() {
    let run = Run::new();
    let failing = Server::of([Answer::CutAfter(200, b"abc"), Answer::Unreached, Answer::Unreached]);
    assert_eq!(run.download(&failing, &sum(b"abcdef"), Some(6)), Err("no route to host".into()));
    let resumed = Server::of([Answer::Whole(206, b"def")]);
    assert_eq!(run.download(&resumed, &sum(b"abcdef"), Some(6)).expect("whole"), b"abcdef");
    assert_eq!(resumed.ranges(), [Some("bytes=3-".to_owned())]);
    assert_eq!(run.received(), 6);
    let nothing = Server::default();
    assert_eq!(run.download(&nothing, &sum(b"abcdef"), Some(6)).expect("kept"), b"abcdef");
    assert!(nothing.ranges().is_empty());
}

#[test]
fn a_server_that_does_not_resume_starts_the_file_over() {
    let run = Run::new();
    let server = Server::of([Answer::CutAfter(200, b"abc"), Answer::Whole(200, b"abcdef")]);
    assert_eq!(run.download(&server, &sum(b"abcdef"), None).expect("whole"), b"abcdef");
    assert_eq!(run.received(), 6);
    let run = Run::new();
    let refused = Server::of([Answer::CutAfter(200, b"abc"), Answer::Whole(416, b""), Answer::Whole(200, b"abcdef")]);
    assert_eq!(run.download(&refused, &sum(b"abcdef"), None).expect("whole"), b"abcdef");
    assert_eq!(refused.ranges()[2], None);
}

#[test]
fn a_busy_server_is_asked_again_and_a_refusal_or_another_checksum_is_not() {
    let run = Run::new();
    let busy = Server::of([Answer::Whole(503, b"no"), Answer::Whole(429, b"no"), Answer::Whole(200, b"abc")]);
    assert_eq!(run.download(&busy, &sum(b"abc"), None).expect("whole"), b"abc");
    let run = Run::new();
    let refused = run.download(&Server::of([Answer::Whole(403, b"no")]), &sum(b"abc"), None);
    assert_eq!(refused, Err("https://example.test/w answered 403".into()));
    let other = run.download(&Server::of([Answer::Whole(200, b"xyz")]), &sum(b"abc"), None).expect_err("checksum");
    assert!(other.contains("checksum"), "{other}");
    assert!(!run.folder.path().join(sum(b"abc")).exists());
    assert!(run.download(&Server::default(), "../x", None).is_err());
}

#[test]
fn a_stopped_download_is_not_tried_again() {
    let run = Run::new();
    run.stop.store(true, Ordering::Relaxed);
    let server = Server::of([Answer::Whole(200, b"abc")]);
    assert_eq!(run.download(&server, &sum(b"abc"), None), Err(STOPPED.into()));
    assert_eq!(server.ranges().len(), 1);
}

#[test]
fn quiet_moments_are_waited_through_up_to_a_point() {
    struct Quiet(u32);
    impl Read for Quiet {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                buf[0] = b'a';
                return Ok(1);
            }
            self.0 -= 1;
            Err(io::Error::new(io::ErrorKind::TimedOut, "waiting"))
        }
    }
    let mut buf = [0];
    assert_eq!(Patient { inner: Quiet(3), quiet: Duration::from_secs(5) }.read(&mut buf).expect("read"), 1);
    let error = Patient { inner: Quiet(u32::MAX), quiet: Duration::ZERO }.read(&mut buf).expect_err("gave up");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn the_pause_doubles_up_to_its_limit() {
    let pauses = [1, 2, 3, 7, 40].map(|failures| PACE.pause(failures).as_secs());
    assert_eq!(pauses, [1, 2, 4, 60, 60]);
}
