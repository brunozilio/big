#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use content::{Edit, Shelf};
use packages::{Edits, Reach};
use serde_json::json;
use support::World;

const STYLE: &str = "output-styles/zz.md";

fn text(word: &str) -> String {
    format!("---\nname: zz\ndescription: {word}\n---\n{word}\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_someone_saved_on_another_server_is_answered_as_a_conflict_and_taken_here() {
    let folder = tempfile::tempdir().map(tempfile::TempDir::keep).expect("folder");
    assert_eq!(content::use_folder(folder.clone()), Ok(()));
    let world = World::new().await;
    let reach: Arc<dyn Reach> = Arc::new(server::supply::Stored(Arc::clone(&world.store)));
    let here = Arc::new(Edits::open(Arc::clone(&reach), &folder, Box::new(|| {})).expect("edits"));
    packages::share_edits(&here);
    let away = tempfile::tempdir().expect("another server");
    let other = Edits::open(reach, away.path(), Box::new(|| {})).expect("edits");

    other.change(&[Edit::of(STYLE, Some(&text("first")))], "ana").expect("created there");
    here.sync().expect("taken");
    let opened = world.get(&format!("/api/library/item?path={STYLE}")).await;
    assert_eq!((opened["revision"].as_i64(), opened["origin"].as_str()), (Some(1), Some("own")), "{opened}");

    other.change(&[Edit::of(STYLE, Some(&text("second"))).seen(Some(1))], "ana").expect("saved there");
    let save = |word: &str, revision: i64| json!({ "path": STYLE, "source": text(word), "revision": revision });
    let (status, refused) = world.send(Method::PUT, "/api/library/item", Some(save("late", 1))).await;
    assert_eq!((status, refused["error"]["code"].as_str()), (StatusCode::CONFLICT, Some("overtaken")), "{refused}");
    let again = world.get(&format!("/api/library/item?path={STYLE}")).await;
    assert_eq!((again["revision"].as_i64(), again["source"].as_str()), (Some(2), Some(text("second").as_str())));
    let (status, saved) = world.send(Method::PUT, "/api/library/item", Some(save("third", 2))).await;
    assert_eq!((status, saved["revision"].as_i64()), (StatusCode::OK, Some(3)), "{saved}");
    other.sync().expect("taken there");
    assert_eq!(std::fs::read_to_string(away.path().join(STYLE)).expect("there"), text("third"));

    let gone = |revision: i64| format!("/api/library/item?path={STYLE}&revision={revision}");
    assert_eq!(world.send(Method::DELETE, &gone(2), None).await.0, StatusCode::CONFLICT);
    assert!(world.send(Method::DELETE, &gone(3), None).await.0.is_success());
    other.sync().expect("taken there");
    assert!(!away.path().join(STYLE).exists());
}
