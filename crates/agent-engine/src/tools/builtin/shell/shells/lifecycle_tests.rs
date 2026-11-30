use super::*;

const LONG: &str = "head -c 3000000 /dev/zero | tr '\\0' 'a'; echo; echo the end";
const LONG_BYTES: usize = 3_000_000 + 1 + 8;

fn ended(client: u64) {
    let deadline = Instant::now() + Duration::from_secs(120);
    let read_to_the_end = || {
        let shells = lock();
        let mut mine = shells.values().filter(|shell| shell.client == client);
        mine.all(|shell| shell.readers.iter().all(std::thread::JoinHandle::is_finished))
    };
    while list(client).iter().any(|(_, _, running)| *running) || !read_to_the_end() {
        assert!(Instant::now() < deadline, "the command never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_finished_command_nobody_read_is_forgotten_after_an_hour() {
    start(&of_client(924), "build", &mut sh("echo built")).expect("start");
    ended(924);
    forget_finished_of(Instant::now() + FORGOTTEN_AFTER / 2, Some(924));
    assert_eq!(list(924).len(), 1);
    forget_finished_of(Instant::now() + FORGOTTEN_AFTER * 2, Some(924));
    assert!(list(924).is_empty());
}

#[test]
fn output_that_outgrew_what_is_kept_says_so_before_the_part_that_is_shown() {
    let (stop, detach) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false));
    let id = start(&of_client(921), "long", &mut sh(LONG)).expect("start");
    let Waited::Exited { output, .. } = wait(&id, Duration::from_secs(120), &stop, &detach) else { panic!("ended") };
    let first = output.lines().next().unwrap_or_default();
    assert!(first.starts_with("[earlier output dropped: showing the last "), "{first:.120}");
    assert!(first.ends_with(&format!(" of {LONG_BYTES} bytes]")), "{first:.120}");
    assert!(output.ends_with("the end"));
}

#[test]
fn a_short_output_is_shown_as_it_is() {
    let (stop, detach) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false));
    let id = start(&of_client(925), "short", &mut sh("echo all of it")).expect("start");
    let Waited::Exited { output, .. } = wait(&id, Duration::from_secs(120), &stop, &detach) else { panic!("ended") };
    assert_eq!(output, "all of it");
}

fn late_line(id: &str, line: &'static str) {
    let mut shells = lock();
    let Some(shell) = shells.get_mut(id) else { panic!("no shell {id}") };
    let (id, output) = (id.to_owned(), Arc::clone(&shell.output));
    shell.readers.push(std::thread::spawn(move || {
        let seen = || lock().get(&id).is_none_or(|shell| shell.exit.is_some());
        while !seen() {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(100));
        output.locked().extend_from_slice(line.as_bytes());
    }));
}

fn told_of(client: u64) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut texts: Vec<String> = Vec::new();
    while !texts.iter().any(|text| text.contains("finished")) {
        assert!(Instant::now() < deadline, "the watch never ended: {texts:?}");
        std::thread::sleep(Duration::from_millis(20));
        texts.extend(crate::tools::inbox::take(client).into_iter().map(|notice| notice.text));
    }
    texts
}

#[test]
fn a_line_read_after_the_exit_was_seen_still_arrives_before_the_end() {
    let id = start(&of_client(931), "late", &mut sh("true")).expect("start");
    late_line(&id, "three\n");
    watch(id, 931, Watch::Lines);
    assert_eq!(told_of(931), ["three", "`late` finished (exit code 0)."]);
}

#[test]
fn the_end_is_announced_once_the_whole_output_can_be_read() {
    let id = start(&of_client(932), "late", &mut sh("true")).expect("start");
    late_line(&id, "three\n");
    watch(id.clone(), 932, Watch::End);
    assert_eq!(told_of(932), ["`late` finished (exit code 0)."]);
    assert_eq!(read(932, &id).expect("kept").text, "three\n");
}

#[test]
fn a_process_left_holding_the_output_does_not_hold_the_end() {
    let id = start(&of_client(933), "left", &mut sh("sleep 20 & echo out")).expect("start");
    let from = Instant::now();
    watch(id.clone(), 933, Watch::End);
    told_of(933);
    assert!(from.elapsed() < Duration::from_secs(15), "{:?}", from.elapsed());
    kill_client(933);
}
