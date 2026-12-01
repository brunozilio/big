#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use objects::testing::Place;
use objects::{Failure, Key, Objects, Put, Source, Span};

fn key(text: &str) -> Key {
    Key::new(text).expect("key")
}

fn text() -> Put {
    Put::of("text/plain")
}

struct Pair {
    _dirs: Vec<tempfile::TempDir>,
    first: Objects,
    second: Objects,
}

fn same_folder() -> Pair {
    let dir = tempfile::tempdir().expect("dir");
    let (first, second) = (Objects::folder(dir.path()), Objects::folder(dir.path()));
    Pair { _dirs: vec![dir], first, second }
}

fn same_place(place: &Place) -> Pair {
    let (one, other) = (tempfile::tempdir().expect("dir"), tempfile::tempdir().expect("dir"));
    let first = Objects::remote(one.path(), place.remote("/big/"));
    let second = Objects::remote(other.path(), place.remote("big"));
    Pair { _dirs: vec![one, other], first, second }
}

fn pairs() -> Vec<Pair> {
    vec![same_folder(), same_place(&Place::start())]
}

#[tokio::test]
async fn what_one_server_keeps_the_other_reads_whole_in_part_and_lists() {
    for pair in pairs() {
        let bytes: Vec<u8> = (0..600_000_u32).map(|at| (at % 251) as u8).collect();
        let mut spool = pair.first.spool().expect("spool");
        bytes.chunks(70_000).for_each(|chunk| spool.write(chunk).expect("written"));
        let one = key("attachments/ab/nota (1) ação.txt");
        let put = pair.first.put(&one, spool.finish().expect("spooled"), text()).await.expect("put");
        assert_eq!(put.size, bytes.len() as u64);

        let meta = pair.second.head(&one).await.expect("head").expect("there");
        assert_eq!((meta.size, meta.content_type.as_str(), meta.sha256), (put.size, "text/plain", put.sha256));
        assert_eq!(pair.second.read(&one, u64::MAX).await.expect("read"), Some(bytes.clone()));
        let span = Span { start: 10, end: 400_000 };
        let part = pair.second.get(&one, Some(span)).await.expect("get").expect("there");
        assert_eq!(part.meta.size, put.size);
        assert_eq!(part.body.collected(u64::MAX).await.expect("part"), bytes[10..=400_000]);
        assert!(pair.second.read(&one, 100).await.is_err(), "over the limit");

        for name in ["a", "b", "c"] {
            pair.first.put(&key(&format!("attachments/cd/{name}")), vec![1], text()).await.expect("put");
        }
        let page = pair.second.list("attachments/cd/", None, 2).await.expect("page");
        assert_eq!(page.objects.iter().map(|found| found.key.as_str()).collect::<Vec<_>>(), [
            "attachments/cd/a",
            "attachments/cd/b"
        ]);
        let rest = pair.second.list("attachments/cd/", page.cursor.as_deref(), 2).await.expect("rest");
        assert_eq!((rest.objects.len(), rest.cursor), (1, None));
        assert_eq!(pair.second.first("attachments/ab/").await.expect("first"), Some(one.clone()));
        assert!(pair.first.list("", None, 1).await.is_err() && pair.first.list("attachments", None, 1).await.is_err());

        assert!(pair.second.delete(&one).await.expect("deleted"));
        assert_eq!(pair.first.head(&one).await.expect("head"), None);
        assert_eq!(pair.first.read(&one, 10).await.expect("read"), None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_one_of_many_concurrent_writers_keeps_an_object_that_must_be_new() {
    for pair in pairs() {
        let one = key("evidence/x/y");
        let mut writers = Vec::new();
        for at in 0..16_u8 {
            let (objects, one) = (if at % 2 == 0 { pair.first.clone() } else { pair.second.clone() }, one.clone());
            writers.push(tokio::spawn(async move { objects.put(&one, vec![at; 1000], text().if_absent()).await }));
        }
        let mut kept = 0;
        for writer in writers {
            match writer.await.expect("writer") {
                Ok(_) => kept += 1,
                Err(error) => assert_eq!(error, Failure::Exists),
            }
        }
        assert_eq!(kept, 1);
        let read = pair.second.read(&one, 2000).await.expect("read").expect("there");
        assert!(read.len() == 1000 && read.iter().all(|byte| *byte == read[0]));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reader_never_sees_a_replaced_object_halfway() {
    for pair in pairs() {
        let one = key("artifacts/ab/page.html");
        pair.first.put(&one, vec![0; 300_000], text()).await.expect("put");
        let done = Arc::new(AtomicBool::new(false));
        let mut writers = Vec::new();
        for (at, objects) in [pair.first.clone(), pair.second.clone()].into_iter().enumerate() {
            let one = one.clone();
            writers.push(tokio::spawn(async move {
                for round in 0..20_u8 {
                    objects.put(&one, vec![round * 2 + at as u8; 300_000], text()).await.expect("put");
                }
            }));
        }
        let (objects, seen, ended) = (pair.second.clone(), one.clone(), Arc::clone(&done));
        let reader = tokio::spawn(async move {
            while !ended.load(Ordering::SeqCst) {
                let read = objects.read(&seen, 400_000).await.expect("read").expect("there");
                assert!(read.len() == 300_000 && read.iter().all(|byte| *byte == read[0]), "a torn read");
            }
        });
        for writer in writers {
            writer.await.expect("writer");
        }
        done.store(true, Ordering::SeqCst);
        reader.await.expect("reader");
        let meta = pair.first.head(&one).await.expect("head").expect("there");
        assert_eq!((meta.size, meta.content_type.as_str()), (300_000, "text/plain"));
    }
}

#[tokio::test]
async fn a_transient_refusal_is_signed_and_sent_again_and_a_permanent_one_is_not() {
    let place = Place::start();
    let pair = same_place(&place);
    let one = key("attachments/ab/a.txt");
    place.refuse(&[503, 429]);
    pair.first.put(&one, b"abc".to_vec(), text()).await.expect("put");
    let sent: Vec<String> = place.seen();
    assert_eq!(sent.len(), 3, "{sent:?}");
    let signatures: std::collections::BTreeSet<&str> = sent.iter().filter_map(|line| line.rsplit(' ').next()).collect();
    assert_eq!(signatures.len(), 3, "each attempt is signed again: {sent:?}");

    place.refuse(&[403]);
    assert!(pair.first.head(&one).await.expect("a renewed access").is_some());
    place.refuse(&[403, 403, 403, 403, 403]);
    assert!(matches!(pair.first.head(&one).await, Err(Failure::Auth(_))));
    place.refuse(&[400]);
    let before = place.seen().len();
    assert!(matches!(pair.first.head(&one).await, Err(Failure::Permanent(_))));
    assert_eq!(place.seen().len(), before + 1);
    place.refuse(&[500; 10]);
    assert!(matches!(pair.first.head(&one).await, Err(Failure::Transient(_))));
}

#[tokio::test]
async fn a_write_whose_answer_was_lost_is_still_ours() {
    let place = Place::start();
    let pair = same_place(&place);
    place.lose_next_answer();
    let kept = pair.first.put(&key("evidence/a/b"), b"mine".to_vec(), text().if_absent()).await;
    assert!(kept.is_ok(), "{kept:?}");
    let other = pair.second.put(&key("evidence/a/b"), b"other".to_vec(), text().if_absent()).await;
    assert_eq!(other, Err(Failure::Exists));
}

#[tokio::test]
async fn a_download_that_is_cut_goes_on_from_where_it_stopped_and_a_changed_object_is_refused() {
    let place = Place::start();
    let pair = same_place(&place);
    let one = key("attachments/ab/big.bin");
    let bytes: Vec<u8> = (0..900_000_u32).map(|at| (at % 253) as u8).collect();
    pair.first.put(&one, bytes.clone(), text()).await.expect("put");
    place.cut_next(2);
    assert_eq!(pair.second.read(&one, u64::MAX).await.expect("read"), Some(bytes));
    place.corrupt();
    let error = pair.second.read(&one, u64::MAX).await.expect_err("corrupted");
    assert!(error.to_string().contains("sha256"), "{error}");
}

#[tokio::test]
async fn an_agent_gets_a_real_path_and_the_folder_hands_its_own_file() {
    let here = same_folder();
    let one = key("attachments/ab12/nota.txt");
    here.first.put(&one, b"oi".to_vec(), text()).await.expect("put");
    let path = here.second.local(&one).await.expect("local").expect("there");
    assert!(path.ends_with("attachments/ab12/nota.txt") && path.starts_with(here.second.local_root("attachments")));

    let place = Place::start();
    let far = same_place(&place);
    far.first.put(&one, b"oi".to_vec(), text()).await.expect("put");
    let path = far.second.local(&one).await.expect("local").expect("there");
    assert_eq!(std::fs::read(&path).expect("copy"), b"oi");
    assert!(path.starts_with(far.second.local_root("attachments")));
    let asked = place.seen().len();
    assert_eq!(far.second.local(&one).await.expect("again"), Some(path.clone()));
    assert_eq!(place.seen().len(), asked, "a copy already here is not fetched again");
    assert_eq!(far.second.local(&key("attachments/ab12/other")).await.expect("none"), None);

    let old = std::path::Path::new("/somewhere/else/attachments/ab12/nota.txt");
    assert_eq!(far.second.restored(old, "attachments"), Some(path.clone()));
    assert_eq!(far.second.restored(std::path::Path::new("/somewhere/else/nota.txt"), "attachments"), None);

    assert_eq!(far.second.forget_unused(&["attachments"], Duration::from_secs(60)), 0);
    assert_eq!(far.second.forget_unused(&["attachments"], Duration::ZERO), 1);
    assert!(!path.exists() && far.second.head(&one).await.expect("head").is_some(), "only the copy goes");
    assert_eq!(here.second.forget_unused(&["attachments"], Duration::ZERO), 0);
    assert!(here.first.head(&one).await.expect("head").is_some(), "the folder's own file is never a copy");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_of_a_folder_are_taken_to_the_place_once_without_replacing_what_is_there() {
    let place = Place::start();
    let dir = tempfile::tempdir().expect("dir");
    for (name, text) in [("attachments/ab/old.txt", "old"), ("artifacts/cd/meta.json", "{}"), ("artifacts/cd/p.html", "<p>")] {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(path, text).expect("file");
    }
    let objects = Objects::remote(dir.path(), place.remote(""));
    objects.put(&key("artifacts/cd/p.html"), b"newer".to_vec(), text()).await.expect("put");
    let kind = |_: &str| "text/plain".to_owned();
    assert_eq!(objects.adopt(&["attachments", "artifacts"], &kind).expect("adopted"), 2);
    assert_eq!(place.keys(), ["artifacts/cd/meta.json", "artifacts/cd/p.html", "attachments/ab/old.txt"]);
    assert_eq!(objects.read(&key("artifacts/cd/p.html"), 10).await.expect("read"), Some(b"newer".to_vec()));
    std::fs::write(dir.path().join("attachments/ab/later.txt"), "x").expect("file");
    assert_eq!(objects.adopt(&["attachments"], &kind).expect("again"), 0, "once per place");
    assert_eq!(Objects::folder(dir.path()).adopt(&["attachments"], &kind).expect("folder"), 0);
}

#[test]
fn the_same_calls_wait_on_a_plain_thread_and_old_files_without_details_are_read() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::create_dir_all(dir.path().join("attachments/ab")).expect("folder");
    std::fs::write(dir.path().join("attachments/ab/.env"), "old").expect("file");
    let objects = Objects::folder(dir.path());
    let found = objects.now().first("attachments/ab/").expect("first").expect("there");
    assert_eq!(found.as_str(), "attachments/ab/.env");
    let meta = objects.now().head(&found).expect("head").expect("there");
    assert_eq!((meta.size, meta.sha256), (3, None));
    assert_eq!(objects.now().read(&found, 10).expect("read"), Some(b"old".to_vec()));
    objects.now().put(&found, Source::Bytes(b"new!".to_vec()), text()).expect("put");
    let kept = objects.now().head(&found).expect("head").expect("there");
    assert_eq!((kept.size, kept.content_type.as_str(), kept.sha256.is_some()), (4, "text/plain", true));
    std::fs::write(dir.path().join("attachments/ab/.env"), "by hand").expect("file");
    assert_eq!(objects.now().read(&found, 10).expect("read"), Some(b"by hand".to_vec()), "a stale detail is ignored");
    assert!(objects.now().delete(&found).expect("deleted") && !objects.now().delete(&found).expect("gone"));
    assert!(!dir.path().join("attachments/ab").exists(), "an emptied folder goes");
}
