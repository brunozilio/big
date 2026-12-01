#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use std::path::Path;
use std::sync::Arc;

use connectors::Provider;
use connectors::config::Configuration;
use connectors::scripted::ScriptedProvider;
use objects::{Failure, Key, Objects, Put, Span};
use server::storage::{Chosen, chosen};

struct Given {
    provider: Arc<dyn Provider>,
    connector: String,
    place: String,
}

fn given(config: &str) -> Option<Given> {
    let var = |name: &str| platform::environment::var(name);
    let (layer, connector) = (var("OBJECTS_TEST_LAYER")?, var("OBJECTS_TEST_CONNECTOR")?);
    let (place, config) = (var("OBJECTS_TEST_PLACE")?, var(config)?);
    let configuration = Configuration::built().with_file(Path::new(&config));
    let entry = format!("connectors/{connector}/index.ts");
    let provider = ScriptedProvider::load_with(Some(Path::new(&layer)), &entry, &configuration).expect("connector");
    Some(Given { provider: Arc::new(provider), connector, place })
}

fn server(given: &Given, data: &Path, prefix: &str) -> Objects {
    let settings = Chosen { connector: &given.connector, place: &given.place, prefix, blocked: "" };
    chosen(data, settings, &[Arc::clone(&given.provider)]).expect("storage")
}

fn key(text: &str) -> Key {
    Key::new(text).expect("key")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a storage: OBJECTS_TEST_LAYER, OBJECTS_TEST_CONNECTOR, OBJECTS_TEST_PLACE and OBJECTS_TEST_CONFIG"]
async fn two_servers_share_the_place_a_connector_describes() {
    let Some(given) = given("OBJECTS_TEST_CONFIG") else { return };
    let (one, two) = (tempfile::tempdir().expect("one"), tempfile::tempdir().expect("two"));
    let prefix = format!("test-{}", uuid::Uuid::new_v4());
    let (first, second) = (server(&given, one.path(), &prefix), server(&given, two.path(), &prefix));
    let bytes: Vec<u8> = (0..24_000_000_u32).map(|at| (at % 251) as u8).collect();
    let big = key("attachments/ab/vídeo da tela (1) & 100%.bin");
    let mut spool = first.spool().expect("spool");
    bytes.chunks(1 << 20).for_each(|chunk| spool.write(chunk).expect("spooled"));
    let put = first.put(&big, spool.finish().expect("spooled"), Put::of("video/webm")).await.expect("put");
    let meta = second.head(&big).await.expect("head").expect("there");
    assert_eq!((meta.size, meta.content_type.as_str(), &meta.sha256), (put.size, "video/webm", &put.sha256));
    assert!(meta.modified > 0);
    assert_eq!(second.read(&big, u64::MAX).await.expect("read"), Some(bytes.clone()));
    let span = Span { start: 1_000_000, end: 9_999_999 };
    let part = second.get(&big, Some(span)).await.expect("get").expect("there");
    assert_eq!(part.body.collected(u64::MAX).await.expect("part"), bytes[1_000_000..10_000_000]);
    let path = second.local(&big).await.expect("local").expect("there");
    assert_eq!(std::fs::metadata(path).expect("copy").len(), put.size);

    let empty = key("attachments/ab/vazio");
    first.put(&empty, Vec::new(), Put::of("text/plain")).await.expect("empty");
    assert_eq!(second.read(&empty, 1).await.expect("read"), Some(Vec::new()));
    let mut writers = Vec::new();
    for at in 0..8_u8 {
        let objects = if at % 2 == 0 { first.clone() } else { second.clone() };
        writers.push(tokio::spawn(async move {
            objects.put(&key("evidence/x/só um"), vec![at; 5000], Put::of("text/plain").if_absent()).await
        }));
    }
    let mut kept = 0;
    for writer in writers {
        match writer.await.expect("writer") {
            Ok(_) => kept += 1,
            Err(error) => assert_eq!(error, Failure::Exists),
        }
    }
    assert_eq!(kept, 1);

    for at in 0..5 {
        first.put(&key(&format!("list/{at} ç+&.txt")), vec![1], Put::of("text/plain")).await.expect("put");
    }
    let (mut cursor, mut seen) = (None, Vec::new());
    loop {
        let page = second.list("list/", cursor.as_deref(), 2).await.expect("page");
        seen.extend(page.objects.into_iter().map(|found| found.key));
        cursor = page.cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen, (0..5).map(|at| format!("list/{at} ç+&.txt")).collect::<Vec<_>>());
    let gone = key("list/nada");
    assert_eq!(second.head(&gone).await.expect("head"), None);
    assert_eq!(second.read(&gone, 1).await.expect("read"), None);
    for name in seen {
        assert!(first.delete(&key(&name)).await.expect("deleted"));
    }
    for left in [big, empty, key("evidence/x/só um")] {
        first.delete(&left).await.expect("deleted");
    }
    assert!(second.first("list/").await.expect("first").is_none());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a storage, and a configuration it refuses in OBJECTS_TEST_REFUSED_CONFIG"]
async fn a_refused_access_and_a_place_that_does_not_exist_are_said() {
    let Some(wrong) = given("OBJECTS_TEST_REFUSED_CONFIG") else { return };
    let dir = tempfile::tempdir().expect("dir");
    let refused = server(&wrong, dir.path(), "x").read(&key("a/b"), 1).await;
    assert!(matches!(refused, Err(Failure::Auth(_))), "{refused:?}");
    let Some(mut elsewhere) = given("OBJECTS_TEST_CONFIG") else { return };
    elsewhere.place = format!("{}-missing", elsewhere.place);
    let missing = server(&elsewhere, dir.path(), "x").read(&key("a/b"), 1).await;
    assert!(matches!(missing, Err(Failure::Permanent(_))), "{missing:?}");
}
