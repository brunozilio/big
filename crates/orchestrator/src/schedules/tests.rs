use std::time::Duration;

use jiff::Zoned;
use jiff::civil::date;
use serde_json::json;
use store::{Application, Binding, Bindings, Repository};

use super::calendars::Kept;
use super::{Calendars, Cron, latest};
use crate::tests::World;

const HOURS: Duration = Duration::from_secs(6 * 3600);

fn at(hour: i8, minute: i8) -> Zoned {
    date(2026, 11, 24).at(hour, minute, 17, 0).in_tz("America/Sao_Paulo").expect("zoned")
}

fn repository(world: &World, id: &str, security: bool) -> Repository {
    Repository {
        id: id.into(),
        directory: world.repo().to_string_lossy().into_owned(),
        bindings: Bindings::from_iter(
            [("forge".to_owned(), Binding::new("gh", &format!("acme/{id}")))]
                .into_iter()
                .chain(security.then(|| ("security".to_owned(), Binding::new("c1", &format!("guid-{id}"))))),
        ),
        ..Repository::default()
    }
}

fn application(world: &World, id: &str, security: bool) -> Application {
    Application {
        id: id.into(),
        name: format!("App {id}"),
        repositories: vec![repository(world, id, security)],
        ..Application::default()
    }
}

const SWEEP: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "sweep",
  triggers: [on("schedule", { cron: "0 5 * * *", applications: "security", zone: "America/Sao_Paulo", title: "Varredura", label: "forge" })],
  async run(ctx) { return await ctx.waitHuman([]); },
});"#;

#[test]
fn the_latest_slot_is_the_last_matching_minute_inside_the_window() {
    let cron = Cron::parse("0 8 * * *").expect("cron");
    let found = latest(&cron, &at(10, 5), HOURS, |_| true).expect("slot");
    assert_eq!((found.hour(), found.minute(), found.second()), (8, 0, 0));
    assert!(latest(&cron, &at(7, 59), HOURS, |_| true).is_none());
    assert!(latest(&cron, &at(14, 1), HOURS, |_| true).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_opens_one_item_per_application_with_the_choice_and_only_once_per_slot() {
    let world = World::new();
    world.store().save_application(&application(&world, "a", true)).expect("a");
    world.store().save_application(&application(&world, "b", false)).expect("b");
    world.workflow("sweep", SWEEP);
    let kernel = world.start().await;
    assert_eq!(kernel.tick_schedules(&at(4, 30)).expect("tick"), 0);
    assert_eq!(kernel.tick_schedules(&at(5, 0)).expect("tick"), 1);
    assert_eq!(kernel.tick_schedules(&at(6, 45)).expect("tick"), 0);
    let items = kernel.items().expect("items");
    assert_eq!(items.len(), 1);
    let kept = kernel.item(&items[0].id).expect("store").expect("item");
    assert_eq!(kept.workflow, "sweep");
    assert_eq!(kept.input["application"]["id"], "a");
    let bound = &kept.input["application"]["repositories"][0]["bindings"]["security"];
    assert_eq!((&bound["connection"], &bound["value"]), (&json!("c1"), &json!("guid-a")));
    assert_eq!(kept.input["title"], "Varredura · App a · 2026-11-24");
    assert_eq!(kept.input["schedule"]["subject"], "schedule:sweep:a/a:2026-11-24T05:00");
    assert_eq!(kept.input["sources"][0]["repository"], "a");
    assert_eq!(kept.input["sources"][0]["kind"], "schedule");
    let tomorrow = date(2026, 11, 25).at(5, 1, 0, 0).in_tz("America/Sao_Paulo").expect("zoned");
    assert_eq!(kernel.tick_schedules(&tomorrow).expect("tick"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_without_applications_opens_a_single_item_and_a_bad_cron_opens_none() {
    let world = World::new();
    let plain = SWEEP.replace(", applications: \"security\"", "");
    world.workflow("sweep", &plain);
    world.workflow("broken", &SWEEP.replace("sweep", "broken").replace("0 5 * * *", "0 5 * *"));
    let kernel = world.start().await;
    assert_eq!(kernel.tick_schedules(&at(5, 3)).expect("tick"), 1);
    let items = kernel.items().expect("items");
    let kept = kernel.item(&items[0].id).expect("store").expect("item");
    assert_eq!(kept.workflow, "sweep");
    assert!(kept.input["application"].is_null());
    assert_eq!(kept.input["title"], "Varredura · 2026-11-24");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_opens_one_item_per_repository_with_the_choice_holding_only_that_repository() {
    let world = World::new();
    let mut shop = application(&world, "shop", false);
    shop.repositories =
        vec![repository(&world, "web", true), repository(&world, "api", false), repository(&world, "jobs", true)];
    world.store().save_application(&shop).expect("shop");
    world.workflow("sweep", SWEEP);
    let kernel = world.start().await;
    assert_eq!(kernel.tick_schedules(&at(5, 0)).expect("tick"), 2);
    let mut titles: Vec<(String, Vec<String>)> = kernel
        .items()
        .expect("items")
        .iter()
        .map(|item| {
            let kept = kernel.item(&item.id).expect("store").expect("item");
            let repositories = kept.input["application"]["repositories"].as_array().cloned().unwrap_or_default();
            let ids = repositories.iter().map(|found| found["id"].as_str().unwrap_or_default().to_owned()).collect();
            (kept.input["title"].as_str().unwrap_or_default().to_owned(), ids)
        })
        .collect();
    titles.sort();
    assert_eq!(
        titles,
        [
            ("Varredura · App shop · acme/jobs · 2026-11-24".to_owned(), vec!["jobs".to_owned()]),
            ("Varredura · App shop · acme/web · 2026-11-24".to_owned(), vec!["web".to_owned()]),
        ]
    );
}

#[test]
fn a_repository_is_labelled_by_the_binding_the_schedule_names_or_else_by_its_folder() {
    let repository = Repository {
        id: "r".into(),
        directory: "/src/shopfront/".into(),
        bindings: Bindings::from([("forge".to_owned(), Binding::new("c", "acme/shop"))]),
        ..Repository::default()
    };
    assert_eq!(super::label_of(&repository, Some("forge")), "acme/shop");
    assert_eq!(super::label_of(&repository, Some("elsewhere")), "shopfront");
    assert_eq!(super::label_of(&repository, None), "shopfront");
}

const PLAIN: &str = r#"import { workflow, on } from "sdk";
export default workflow({
  name: "NAME",
  triggers: [on("schedule", FILTER)],
  async run(ctx) { return await ctx.waitHuman([]); },
});"#;

fn scheduled(world: &World, name: &str, filter: &str) {
    world.workflow(name, &PLAIN.replace("NAME", name).replace("FILTER", filter));
}

fn moment(text: &str) -> Zoned {
    text.parse().expect("zoned")
}

fn slots(kernel: &crate::Handle) -> Vec<String> {
    let items = kernel.items().expect("items");
    let mut found: Vec<String> = items
        .iter()
        .map(|item| kernel.item(&item.id).expect("store").expect("item").input["schedule"]["subject"].to_string())
        .collect();
    found.sort();
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_fires_from_the_first_to_the_last_day_of_its_window_in_its_own_zone() {
    let world = World::new();
    scheduled(
        &world,
        "late",
        r#"{ cron: "30 23 * * *", zone: "America/Sao_Paulo", from: "2026-11-24", until: "2026-11-25" }"#,
    );
    let kernel = world.start().await;
    let fired = |at: &str| kernel.tick_schedules(&moment(at)).expect("tick");
    assert_eq!(fired("2026-11-23T23:30:05-03:00[America/Sao_Paulo]"), 0, "the day before");
    assert_eq!(fired("2026-11-24T03:00:00+00:00[UTC]"), 0, "the slot of the day before does not come late");
    assert_eq!(fired("2026-11-25T02:30:05+00:00[UTC]"), 1, "still the first day in the zone of the schedule");
    assert_eq!(fired("2026-11-26T02:30:05+00:00[UTC]"), 1, "the last day counts whole");
    assert_eq!(fired("2026-11-27T02:30:05+00:00[UTC]"), 0, "the day after");
    let days = ["2026-11-24T23:30", "2026-11-25T23:30"].map(|day| format!("\"schedule:late:-:{day}\""));
    assert_eq!(slots(&kernel), days);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_slot_of_the_window_is_caught_up_only_inside_the_catch_up_window() {
    let world = World::new();
    scheduled(&world, "hourly", r#"{ cron: "0 * * * *", zone: "America/Sao_Paulo", until: "2026-11-24" }"#);
    let kernel = world.start().await;
    let fired = |at: &str| kernel.tick_schedules(&moment(at)).expect("tick");
    assert_eq!(fired("2026-11-25T05:01:00-03:00[America/Sao_Paulo]"), 0, "eleven at night is six hours and a minute ago");
    assert_eq!(fired("2026-11-25T00:30:00-03:00[America/Sao_Paulo]"), 1);
    assert_eq!(fired("2026-11-25T01:30:00-03:00[America/Sao_Paulo]"), 0);
    assert_eq!(slots(&kernel), ["\"schedule:hourly:-:2026-11-24T23:00\""]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clock_change_neither_repeats_a_slot_nor_leaves_the_window() {
    let world = World::new();
    let zone = r#"zone: "America/New_York""#;
    scheduled(&world, "back", &format!(r#"{{ cron: "30 1 * * *", {zone}, from: "2026-11-01", until: "2026-11-01" }}"#));
    scheduled(&world, "ahead", &format!(r#"{{ cron: "30 2 * * *", {zone}, from: "2026-03-08", until: "2026-03-08" }}"#));
    let kernel = world.start().await;
    let fired = |at: &str| kernel.tick_schedules(&moment(at)).expect("tick");
    assert_eq!(fired("2026-03-08T04:00:00-04:00[America/New_York]"), 0, "that hour does not exist on that day");
    assert_eq!(fired("2026-11-01T01:30:10-04:00[America/New_York]"), 1);
    assert_eq!(fired("2026-11-01T01:30:10-05:00[America/New_York]"), 0, "the repeated hour is the same slot");
    assert_eq!(slots(&kernel), ["\"schedule:back:-:2026-11-01T01:30\""]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slot_is_not_fired_twice_by_a_restart() {
    let world = World::new();
    scheduled(&world, "daily", r#"{ cron: "0 9 * * *", zone: "UTC", until: "2026-12-31", input: { text: "x" } }"#);
    let at = moment("2026-11-24T09:00:10+00:00[UTC]");
    let kernel = world.start().await;
    assert_eq!(kernel.tick_schedules(&at).expect("tick"), 1);
    drop(kernel);
    let again = world.start().await;
    assert_eq!(again.tick_schedules(&at).expect("tick"), 0);
    assert_eq!(again.items().expect("items").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_input_of_a_schedule_reaches_the_item_under_what_the_host_fills() {
    let world = World::new();
    scheduled(&world, "week", r#"{ cron: "0 9 * * *", zone: "UTC", title: "Week", input: { text: "Close the week", extra: [1] } }"#);
    scheduled(&world, "sly", r#"{ cron: "0 9 * * *", zone: "UTC", input: { creator: "ana" } }"#);
    let kernel = world.start().await;
    assert_eq!(kernel.tick_schedules(&moment("2026-11-24T09:00:10+00:00[UTC]")).expect("tick"), 1);
    let kept = kernel.item(&kernel.items().expect("items")[0].id).expect("store").expect("item");
    assert_eq!((&kept.input["text"], &kept.input["extra"]), (&json!("Close the week"), &json!([1])));
    assert_eq!(kept.input["title"], "Week · 2026-11-24");
    assert_eq!(kept.input["sources"][0]["kind"], "schedule");
    let why = kernel.loads("sly").expect_err("refused").to_string();
    assert!(why.contains("on('schedule'): input cannot set creator"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_with_an_option_it_does_not_have_is_refused_when_the_workflow_loads() {
    let world = World::new();
    scheduled(&world, "typo", r#"{ cron: "0 9 * * *", untill: "2026-12-31" }"#);
    scheduled(&world, "wrong", r#"{ cron: "0 9 * * *", until: "31/12/2026" }"#);
    scheduled(&world, "fine", r#"{ cron: "0 9 * * *", businessDays: true }"#);
    let kernel = world.start().await;
    let why = |name: &str| kernel.loads(name).expect_err("refused").to_string();
    assert!(why("typo").contains("a schedule has no untill; the closest is until"), "{}", why("typo"));
    assert!(why("wrong").contains("until is a date like 2026-12-31"), "{}", why("wrong"));
    kernel.loads("fine").expect("loads");
}

async fn calendars(kernel: &crate::Handle, kept: &mut Kept, at: &Zoned) -> Calendars {
    let owners = kernel.calendar_owners().expect("owners");
    kept.refreshed(&kernel.shared, owners, at).await
}

fn calendar_connection(world: &World) {
    let record = store::ConnectionRecord {
        id: "days".into(),
        provider: "fake".into(),
        label: "Days".into(),
        account: None,
        capabilities: vec!["calendar".into()],
        settings: json!({}),
    };
    world.store().save_connection(&record).expect("connection");
}

const BUSINESS: &str = r#"{ cron: "0 9 * * *", zone: "UTC", businessDays: true }"#;

#[tokio::test(flavor = "multi_thread")]
async fn business_days_skip_the_weekend_and_the_holidays_of_the_owner_s_calendar() {
    let world = World::new();
    scheduled(&world, "weekday", BUSINESS);
    scheduled(&world, "every", r#"{ cron: "0 9 * * *", zone: "UTC" }"#);
    calendar_connection(&world);
    world.provider.always("calendar.holidays", json!({ "holidays": [{ "date": "2026-12-25", "name": "Rest" }] }));
    let kernel = world.start().await;
    let mut kept = Kept::default();
    for (day, fired) in [("24", 2), ("25", 1), ("26", 1), ("27", 1), ("28", 2)] {
        let at = moment(&format!("2026-12-{day}T09:00:10+00:00[UTC]"));
        let read = calendars(&kernel, &mut kept, &at).await;
        assert_eq!(kernel.tick_schedules_with(&at, &read).expect("tick"), fired, "day {day}");
    }
    assert_eq!(world.provider.count("calendar.holidays"), 1, "the calendar read is kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_that_cannot_be_read_makes_only_its_schedule_wait_and_it_catches_up_once_it_is_read() {
    let world = World::new();
    scheduled(&world, "weekday", BUSINESS);
    scheduled(&world, "every", r#"{ cron: "0 9 * * *", zone: "UTC" }"#);
    calendar_connection(&world);
    world.provider.then("calendar.holidays", crate::tests::Reply::Fail(connectors::ActionError::permanent("down")));
    let kernel = world.start().await;
    let at = moment("2026-12-24T09:00:10+00:00[UTC]");
    let unread = calendars(&kernel, &mut Kept::default(), &at).await;
    assert_eq!(kernel.tick_schedules_with(&at, &unread).expect("tick"), 1);
    assert_eq!(slots(&kernel), ["\"schedule:every:-:2026-12-24T09:00\""]);
    world.provider.always("calendar.holidays", json!({ "holidays": [] }));
    let later = moment("2026-12-24T11:00:00+00:00[UTC]");
    let read = calendars(&kernel, &mut Kept::default(), &later).await;
    assert_eq!(kernel.tick_schedules_with(&later, &read).expect("tick"), 1);
    let next = moment("2026-12-25T09:00:10+00:00[UTC]");
    assert_eq!(kernel.tick_schedules_with(&next, &Calendars::default()).expect("tick"), 1, "nothing read yet: it waits");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_calendar_connected_business_days_are_monday_to_friday() {
    let world = World::new();
    scheduled(&world, "weekday", BUSINESS);
    let kernel = world.start().await;
    let mut kept = Kept::default();
    for (day, fired) in [("25", 1), ("26", 0), ("27", 0)] {
        let at = moment(&format!("2026-12-{day}T09:00:10+00:00[UTC]"));
        let read = calendars(&kernel, &mut kept, &at).await;
        assert_eq!(kernel.tick_schedules_with(&at, &read).expect("tick"), fired, "day {day}");
    }
    assert_eq!(world.provider.count("calendar.holidays"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_calendars_the_owner_of_the_item_reaches_are_asked() {
    let world = World::new();
    scheduled(&world, "weekday", BUSINESS);
    calendar_connection(&world);
    world.store().set_owner(store::ownership::CONNECTION, "days", "ana").expect("owned");
    let kernel = world.start().await;
    let at = moment("2026-12-25T09:00:10+00:00[UTC]");
    calendars(&kernel, &mut Kept::default(), &at).await;
    assert_eq!(world.provider.count("calendar.holidays"), 0, "the connection is of someone else");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_a_removed_routine_made_still_opens() {
    let world = World::new();
    scheduled(&world, "daily", r#"{ cron: "0 9 * * *", zone: "UTC" }"#);
    let kernel = world.start().await;
    let subject = "routine:r-1:2026-11-24T09:00:00Z";
    let input = json!({
        "title": "Old", "schedule": { "subject": subject, "cron": "0 9 * * *" }, "creator": "ana",
        "routine": { "id": "r-1", "version": 2 }, "sources": [{ "kind": "routine", "subject": subject }],
    });
    let id = kernel.create_item("daily", input).expect("item");
    assert_eq!(kernel.item(&id).expect("store").expect("item").input["routine"]["id"], "r-1");
    assert!(kernel.summary(&id).expect("summary").is_some());
}
