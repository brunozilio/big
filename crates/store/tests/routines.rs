#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[macro_use]
mod common;

use common::Fresh;
use domain::routine::{Routine, Status, Target};
use serde_json::json;
use store::Revision;

fn routine(id: &str, owner: &str) -> Routine {
    Routine {
        schema_version: domain::routine::SCHEMA_VERSION,
        id: id.into(),
        version: 0,
        status: Status::Failed,
        owner: owner.into(),
        title: "Relatório".into(),
        workflow: "report".into(),
        input: json!({ "note": "first" }),
        cron: "0 9 * * 1".into(),
        zone: "America/Sao_Paulo".into(),
        from: None,
        until: None,
        target: Target { person: owner.into(), application: None },
        business_days: false,
        calendar: None,
        starter: None,
        reason: Some("ignored".into()),
        created: 1_000,
        at: 1_000,
    }
}

fn editing_a_routine_keeps_every_version(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
    let first = store.create_routine(&routine("r1", "ana")).expect("created");
    assert_eq!((first.version, first.status, first.reason.as_deref()), (1, Status::Active, None));
    let edited = Routine { cron: "0 10 * * 1".into(), owner: "intruder".into(), created: 9, ..first.clone() };
    let Revision::Done(second) = store.revise_routine(1, &edited).expect("revised") else { panic!("not revised") };
    assert_eq!(
        (second.version, second.status, second.owner.as_str(), second.created),
        (2, Status::Active, "ana", 1_000)
    );
    assert_eq!(store.revise_routine(1, &edited).expect("stale"), Revision::Stale { current: 2 });
    let versions = store.routine_versions("r1").expect("versions");
    let shown: Vec<(u32, Status, &str)> =
        versions.iter().map(|kept| (kept.version, kept.status, kept.cron.as_str())).collect();
    assert_eq!(shown, [(1, Status::Updated, "0 9 * * 1"), (2, Status::Active, "0 10 * * 1")]);
    let reopened = place.open(0);
    assert_eq!(reopened.routine("r1").expect("read").map(|kept| kept.version), Some(2));
    assert_eq!(reopened.revise_routine(2, &routine("nobody", "ana")).expect("missing"), Revision::Missing);
}

fn the_current_version_closes_once(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
    store.create_routine(&routine("r1", "ana")).expect("r1");
    store.create_routine(&routine("r2", "bia")).expect("r2");
    assert!(store.create_routine(&routine("r2", "bia")).is_err(), "the same id is not created twice");
    assert!(store.close_routine("r1", 1, Status::Fulfilled, None).expect("closed"));
    assert!(!store.close_routine("r1", 1, Status::Failed, Some("late")).expect("closed once"));
    let active: Vec<String> = store.active_routines().expect("active").into_iter().map(|kept| kept.id).collect();
    assert_eq!(active, ["r2"]);
    let mine: Vec<String> = store.routines_of("ana").expect("mine").into_iter().map(|kept| kept.id).collect();
    assert_eq!(mine, ["r1"]);
    assert!(store.close_routine("r2", 1, Status::Failed, Some("the workflow is gone")).expect("failed"));
    let failed = store.routine("r2").expect("read").expect("r2");
    assert_eq!((failed.status, failed.reason.as_deref()), (Status::Failed, Some("the workflow is gone")));
    let canceled = store.cancel_routine("r2").expect("canceled").expect("r2");
    assert_eq!((canceled.status, canceled.reason.as_deref()), (Status::Canceled, None));
    assert_eq!(store.revise_routine(1, &canceled).expect("closed"), Revision::Closed(Status::Canceled));
    assert_eq!(store.routines().expect("all").len(), 2);
    assert!(store.cancel_routine("nobody").expect("missing").is_none());
}

fn edits_racing_for_the_same_version_make_one_next_version_and_the_rest_stale(fresh: Fresh) {
    let place = fresh();
    let first = place.open(0).create_routine(&routine("r1", "ana")).expect("created");
    for round in 1..=4u32 {
        let stores: Vec<_> = (0..4).map(|_| place.open(0)).collect();
        let answers: Vec<Revision> = std::thread::scope(|scope| {
            let racing: Vec<_> = stores
                .iter()
                .map(|store| {
                    let edited = Routine { cron: format!("0 {round} * * 1"), ..first.clone() };
                    scope.spawn(move || store.revise_routine(round, &edited).expect("no error, only stale"))
                })
                .collect();
            racing.into_iter().map(|handle| handle.join().expect("joined")).collect()
        });
        let done = answers.iter().filter(|answer| matches!(answer, Revision::Done(_))).count();
        assert_eq!(done, 1, "{answers:?}");
        let fair = |answer: &Revision| match answer {
            Revision::Done(_) => true,
            Revision::Stale { current } => *current == round + 1,
            _ => false,
        };
        assert!(answers.iter().all(fair), "{answers:?}");
    }
    assert_eq!(place.open(0).routine_versions("r1").expect("versions").len(), 5);
}

scenarios!(
    editing_a_routine_keeps_every_version,
    the_current_version_closes_once,
    edits_racing_for_the_same_version_make_one_next_version_and_the_rest_stale,
);
