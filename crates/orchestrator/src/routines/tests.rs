use domain::Language;
use domain::calendar::{Calendar, Holiday};
use domain::routine::{Routine, Status, Target};
use jiff::Zoned;
use jiff::civil::date;
use serde_json::json;

use super::{Draft, Refused, starters_in};
use crate::schedules::{Calendars, Due};
use crate::tests::World;

const REPORT: &str = r#"import { workflow } from "sdk";
export default workflow({
  name: "report",
  async run(ctx) { return await ctx.waitHuman([]); },
});"#;

fn at(year: i16, month: i8, day: i8, hour: i8, minute: i8) -> Zoned {
    date(year, month, day).at(hour, minute, 0, 0).in_tz("America/Sao_Paulo").expect("zoned")
}

fn draft(cron: &str) -> Draft {
    Draft {
        title: "Relatório".into(),
        workflow: "report".into(),
        input: json!({ "note": "v1", "application": { "id": "forged" }, "sources": [], "routine": { "id": "x" } }),
        cron: cron.into(),
        zone: "America/Sao_Paulo".into(),
        ..Draft::default()
    }
}

fn kept(owner: &str, cron: &str) -> Routine {
    Routine {
        schema_version: domain::routine::SCHEMA_VERSION,
        id: format!("r-{owner}"),
        version: 1,
        status: Status::Active,
        owner: owner.into(),
        title: "Relatório".into(),
        workflow: "report".into(),
        input: json!({ "note": "v1" }),
        cron: cron.into(),
        zone: "America/Sao_Paulo".into(),
        from: None,
        until: None,
        target: Target { person: owner.into(), application: None },
        business_days: false,
        calendar: None,
        starter: None,
        reason: None,
        created: 0,
        at: 0,
    }
}

fn christmas() -> Calendars {
    let holidays = [Holiday { date: date(2026, 12, 25), name: "Natal".into() }];
    Calendars::from([(("ana".to_owned(), "feriados".to_owned()), Calendar::default().with(holidays))])
}

#[test]
fn a_starter_comes_from_the_content_with_the_cron_its_phrase_reads_as() {
    let folder = super::interpret::tests::ruled();
    let starters = folder.path().join("routines/starters");
    std::fs::create_dir_all(&starters).expect("dir");
    let declared = r#"export function routines({ language }) {
        return [
            { id: "weekly", title: `Weekly ${language}`, workflow: "report", text: "weekly" },
            { id: "unread", workflow: "report", text: "whenever" },
            { id: "given", workflow: "report", cron: "0 8 * * *" },
            { workflow: "report", cron: "0 8 * * *" },
        ];
    }"#;
    std::fs::write(starters.join("office.ts"), declared).expect("starters");
    std::fs::write(starters.join("office.test.ts"), declared).expect("test");
    let found = starters_in(Some(folder.path()), Language::English);
    let office: Vec<&super::Starter> = found.iter().filter(|starter| starter.area == "office").collect();
    let ids: Vec<&str> = office.iter().map(|starter| starter.id.as_str()).collect();
    assert_eq!(ids, ["office/weekly", "office/given"]);
    assert_eq!((office[0].cron.as_str(), office[0].business_days, office[0].title.as_str()), ("0 7 * * 2", true, "Weekly en"));
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_a_routine_makes_version_two_and_a_bad_draft_is_refused() {
    let world = World::new();
    world.workflow("report", REPORT);
    let kernel = world.start().await;
    let first = kernel.create_routine("ana", draft("0 9 * * 1")).expect("store").expect("created");
    assert_eq!((first.version, first.status, first.target.person.as_str()), (1, Status::Active, "ana"));
    let edited = Draft { input: json!({ "note": "v2" }), ..draft("0 10 * * 1") };
    let second = kernel.revise_routine(&first.id, 1, edited.clone()).expect("store").expect("revised");
    assert_eq!((second.version, second.cron.as_str(), second.input["note"].as_str()), (2, "0 10 * * 1", Some("v2")));
    assert_eq!(kernel.revise_routine(&first.id, 1, edited).expect("store"), Err(Refused::Stale(2)));
    let versions = kernel.routine_versions(&first.id).expect("versions");
    assert_eq!(versions.iter().map(|kept| kept.status).collect::<Vec<_>>(), [Status::Updated, Status::Active]);
    let refused = |draft: Draft| kernel.create_routine("ana", draft).expect("store").err();
    assert_eq!(
        refused(Draft { workflow: "nope".into(), ..draft("0 9 * * 1") }),
        Some(Refused::Workflow("nope".into()))
    );
    assert!(matches!(refused(draft("0 9 * *")), Some(Refused::Cron(_))));
    assert_eq!(
        refused(Draft { zone: "Mars/Base".into(), ..draft("0 9 * * 1") }),
        Some(Refused::Zone("Mars/Base".into()))
    );
    assert_eq!(refused(Draft { from: Some(10), until: Some(5), ..draft("0 9 * * 1") }), Some(Refused::Window));
    let other = Target { person: "bia".into(), application: None };
    assert_eq!(refused(Draft { target: Some(other), ..draft("0 9 * * 1") }), Some(Refused::Person("bia".into())));
    assert_eq!(refused(Draft { owner: Some("bia".into()), ..draft("0 9 * * 1") }), Some(Refused::Person("bia".into())));
    let same = Draft { owner: Some("ana".into()), target: Some(Target { person: "ana".into(), application: None }), ..draft("0 9 * * 1") };
    assert!(kernel.create_routine("ana", same).expect("store").is_ok(), "naming oneself is fine");
    let pushed = Draft { owner: Some("bia".into()), ..draft("0 11 * * 1") };
    assert_eq!(kernel.revise_routine(&first.id, 2, pushed).expect("store"), Err(Refused::Person("bia".into())));
    assert_eq!(kernel.routines_of(Some("ana")).expect("mine").len(), 2);
    let canceled = kernel.cancel_routine(&first.id).expect("store").expect("canceled");
    assert_eq!(canceled.status, Status::Canceled);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routine_fires_once_per_slot_for_its_person_and_as_a_routine() {
    let world = World::new();
    world.workflow("report", REPORT);
    world.store().create_routine(&kept("ana", "0 9 * * 1")).expect("routine");
    let kernel = world.start().await;
    let none = Calendars::new();
    assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 8, 59), &none).expect("tick"), 0);
    assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 9, 1), &none).expect("tick"), 1);
    assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 9, 30), &none).expect("tick"), 0);
    let revised = Routine { input: json!({ "note": "v2" }), ..kept("ana", "0 9 * * 1") };
    world.store().revise_routine(1, &revised).expect("revised");
    assert_eq!(
        kernel.tick_routines(&at(2026, 11, 30, 9, 40), &none).expect("tick"),
        0,
        "v2 does not fire the same slot"
    );
    let items = kernel.items().expect("items");
    let item = kernel.item(&items[0].id).expect("store").expect("item");
    assert_eq!(item.input["owner"], "ana");
    assert_eq!(item.input["routine"], json!({ "id": "r-ana", "version": 1 }));
    assert_eq!(item.input["note"], "v1");
    assert!(item.input["application"].is_null(), "the input of the person does not choose the application");
    assert_eq!(item.input["sources"][0]["kind"], "routine");
    assert_eq!(item.input["title"], "Relatório · 2026-11-30");
    assert_eq!(item.input["schedule"]["subject"], "routine:r-ana:2026-11-30T12:00:00Z");
    assert_eq!(crate::policy::surface_of(&item), domain::safety::permission::Surface::Routine);
    assert_eq!(kernel.tick_routines(&at(2026, 12, 7, 9, 2), &none).expect("tick"), 1);
    let latest = kernel.items().expect("items").into_iter().map(|item| kernel.item(&item.id)).collect::<Vec<_>>();
    assert!(
        latest
            .iter()
            .flatten()
            .flatten()
            .any(|item| item.input["routine"]["version"] == 2 && item.input["note"] == "v2")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_routine_does_not_fire_and_is_fulfilled() {
    let world = World::new();
    world.workflow("report", REPORT);
    let until = at(2026, 11, 29, 23, 0).timestamp().as_millisecond();
    world.store().create_routine(&Routine { until: Some(until), ..kept("ana", "0 9 * * 1") }).expect("routine");
    let future = at(2026, 12, 7, 0, 0).timestamp().as_millisecond();
    world.store().create_routine(&Routine { from: Some(future), ..kept("bia", "0 9 * * 1") }).expect("routine");
    let kernel = world.start().await;
    assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 9, 5), &Calendars::new()).expect("tick"), 0);
    let ana = kernel.routine("r-ana").expect("store").expect("ana");
    assert_eq!(ana.status, Status::Fulfilled);
    assert_eq!(kernel.routine("r-bia").expect("store").expect("bia").status, Status::Active, "not in force yet");
    assert!(kernel.items().expect("items").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_holiday_skips_the_day_and_a_missing_calendar_waits() {
    let world = World::new();
    world.workflow("report", REPORT);
    let routine = Routine { business_days: true, calendar: Some("feriados".into()), ..kept("ana", "0 9 * * 1-5") };
    world.store().create_routine(&routine).expect("routine");
    let kernel = world.start().await;
    let christmas_day = at(2026, 12, 25, 9, 5);
    assert_eq!(kernel.due(&routine, &christmas_day, &christmas()), Due::Wait);
    assert_eq!(kernel.due(&routine, &at(2026, 12, 24, 9, 5), &Calendars::new()), Due::Wait, "no calendar yet");
    assert_eq!(kernel.tick_routines(&christmas_day, &christmas()).expect("tick"), 0);
    assert_eq!(kernel.tick_routines(&at(2026, 12, 24, 9, 5), &christmas()).expect("tick"), 1);
    assert_eq!(kernel.tick_routines(&at(2026, 12, 28, 9, 5), &christmas()).expect("tick"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routine_whose_workflow_is_gone_fails_with_the_reason() {
    let world = World::new();
    world.store().create_routine(&kept("ana", "0 9 * * 1")).expect("routine");
    let kernel = world.start().await;
    assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 9, 1), &Calendars::new()).expect("tick"), 0);
    let failed = kernel.routine("r-ana").expect("store").expect("ana");
    assert_eq!((failed.status, failed.reason.as_deref()), (Status::Failed, Some("there is no workflow named report")));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_application_of_someone_else_is_refused_and_a_vanished_one_fails_the_routine() {
    let world = World::new();
    world.workflow("report", REPORT);
    let shop = store::Application { id: "shop".into(), name: "Loja".into(), ..store::Application::default() };
    world.store().save_application(&shop).expect("shop");
    world.store().set_owner(store::ownership::APPLICATION, "shop", "bia").expect("owner");
    let kernel = world.start().await;
    let theirs = Draft { application: Some("shop".into()), ..draft("0 9 * * 1") };
    let refused = kernel.create_routine("ana", theirs.clone()).expect("store");
    assert_eq!(refused, Err(Refused::Application("shop".into())));
    let mine = kernel.create_routine("bia", theirs).expect("store").expect("created");
    assert_eq!(mine.target.application.as_deref(), Some("shop"));
    kernel.cancel_routine(&mine.id).expect("store");
    let gone = Routine { target: Target { person: "ana".into(), application: Some("gone".into()) }, ..kept("ana", "0 9 * * 1") };
    world.store().create_routine(&gone).expect("routine");
    assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 9, 1), &Calendars::new()).expect("tick"), 0);
    let failed = kernel.routine("r-ana").expect("store").expect("ana");
    assert_eq!((failed.status, failed.reason.as_deref()), (Status::Failed, Some("there is no application named gone")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routine_stops_when_its_person_may_not_run_any_more_and_waits_while_that_is_unknown() {
    for (may, status) in [(Some(false), Status::Failed), (None, Status::Active)] {
        let world = World::new();
        world.workflow("report", REPORT);
        world.store().create_routine(&kept("ana", "0 9 * * 1")).expect("routine");
        let kernel = world.start_with(|config| config.may_run = std::sync::Arc::new(move |_| may)).await;
        assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 9, 1), &Calendars::new()).expect("tick"), 0);
        assert_eq!(kernel.routine("r-ana").expect("store").expect("ana").status, status);
        assert!(kernel.items().expect("items").is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_routine_of_a_shared_workflow_runs_under_the_account_of_the_workflow() {
    let world = World::new();
    world.workflow("report", REPORT);
    world.store().set_service_owner("service:workflow:report", "group:a").expect("account");
    world.store().create_routine(&kept("ana", "0 9 * * 1")).expect("routine");
    let kernel = world.start().await;
    assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 9, 1), &Calendars::new()).expect("tick"), 1);
    let id = kernel.items().expect("items")[0].id.clone();
    let item = kernel.item(&id).expect("store").expect("item");
    assert_eq!((item.input["owner"].as_str(), item.input["creator"].as_str()), (Some("service:workflow:report"), Some("ana")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_application_that_left_the_reach_of_its_person_fails_the_routine() {
    let world = World::new();
    world.workflow("report", REPORT);
    let shop = store::Application { id: "shop".into(), name: "Loja".into(), ..store::Application::default() };
    world.store().save_application(&shop).expect("shop");
    world.store().set_owner(store::ownership::APPLICATION, "shop", "ana").expect("owner");
    let target = Target { person: "ana".into(), application: Some("shop".into()) };
    world.store().create_routine(&Routine { target, ..kept("ana", "0 9 * * 1") }).expect("routine");
    let kernel = world.start().await;
    assert_eq!(kernel.tick_routines(&at(2026, 11, 30, 9, 1), &Calendars::new()).expect("tick"), 1);
    world.store().set_owner(store::ownership::APPLICATION, "shop", "bia").expect("moved");
    assert_eq!(kernel.tick_routines(&at(2026, 12, 7, 9, 1), &Calendars::new()).expect("tick"), 0);
    assert_eq!(kernel.routine("r-ana").expect("store").expect("ana").status, Status::Failed);
}

#[test]
fn a_calendar_is_looked_up_per_person() {
    let routine = Routine { calendar: Some("feriados".into()), ..kept("bia", "0 9 * * 1") };
    let wanted = crate::schedules::calendars::wanted(&[routine]);
    assert_eq!(wanted.into_iter().collect::<Vec<_>>(), [("bia".to_owned(), "feriados".to_owned())]);
}
