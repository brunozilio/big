use jiff::civil::{Weekday, date};
use serde_json::json;

use super::*;

fn christmas() -> Calendar {
    Calendar::default().with([Holiday { date: date(2026, 12, 25), name: "Natal".into() }])
}

#[test]
fn a_weekend_and_a_holiday_are_not_business_days() {
    let calendar = christmas();
    assert!(calendar.is_business_day(date(2026, 12, 24)));
    assert!(!calendar.is_business_day(date(2026, 12, 25)));
    assert!(!calendar.is_business_day(date(2026, 12, 26)));
    assert!(!calendar.is_business_day(date(2026, 12, 27)));
    assert_eq!(calendar.holiday(date(2026, 12, 25)), Some("Natal"));
    assert_eq!(calendar.next_business_day(date(2026, 12, 25)), Some(date(2026, 12, 28)));
}

#[test]
fn adding_business_days_skips_holidays_and_weekends() {
    let calendar = christmas();
    assert_eq!(calendar.add_business_days(date(2026, 12, 24), 0), Some(date(2026, 12, 24)));
    assert_eq!(calendar.add_business_days(date(2026, 12, 24), 1), Some(date(2026, 12, 28)));
    assert_eq!(calendar.add_business_days(date(2026, 12, 23), 3), Some(date(2026, 12, 29)));
    assert_eq!(calendar.business_days_between(date(2026, 12, 23), date(2026, 12, 29)), 3);
    assert_eq!(calendar.business_days_between(date(2026, 12, 29), date(2026, 12, 23)), 0);
}

#[test]
fn a_calendar_with_no_business_day_answers_none_instead_of_looping() {
    let never = Calendar::new([
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ]);
    assert_eq!(never.next_business_day(date(2026, 1, 1)), None);
    assert_eq!(never.add_business_days(date(2026, 1, 1), 2), None);
}

#[test]
fn the_connector_declares_the_holidays_and_may_declare_the_weekend() {
    let answer = json!({ "holidays": [{ "date": "2026-12-25", "name": "Natal" }, { "date": " 2027-01-01 " }], "weekend": [5, 6] });
    let calendar = Calendar::declared(&answer).expect("calendar");
    assert_eq!(calendar.weekend(), [Weekday::Friday, Weekday::Saturday]);
    assert!(calendar.is_business_day(date(2026, 12, 27)));
    assert_eq!(calendar.holiday(date(2027, 1, 1)), Some(""));
    assert_eq!(Calendar::declared(&json!({ "holidays": [] })).expect("empty").weekend().len(), 2);
}

#[test]
fn a_malformed_answer_is_refused() {
    assert!(Calendar::declared(&json!({})).is_err());
    assert!(Calendar::declared(&json!({ "holidays": [{ "date": "25/12/2026" }] })).is_err());
    assert!(Calendar::declared(&json!({ "holidays": [{ "name": "x" }] })).is_err());
    assert!(Calendar::declared(&json!({ "holidays": [], "weekend": [0] })).is_err());
    assert!(Calendar::declared(&json!({ "holidays": [], "weekend": "sat" })).is_err());
}
