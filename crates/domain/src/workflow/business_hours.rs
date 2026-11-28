use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::calendar::Calendar;

const HORIZON_DAYS: usize = 3_660;

#[derive(Clone, Debug)]
pub struct BusinessHours {
    calendar: Option<Calendar>,
    zone: TimeZone,
}

fn timestamp(ms: u64) -> Timestamp {
    Timestamp::from_millisecond(i64::try_from(ms).unwrap_or(i64::MAX)).unwrap_or(Timestamp::MAX)
}

fn millis(at: Timestamp) -> u64 {
    u64::try_from(at.as_millisecond()).unwrap_or(0)
}

fn next_day(day: Date, zone: &TimeZone) -> Option<Timestamp> {
    day.tomorrow().ok()?.to_zoned(zone.clone()).ok().map(|zoned| zoned.timestamp())
}

impl BusinessHours {
    pub fn wall() -> BusinessHours {
        BusinessHours { calendar: None, zone: TimeZone::UTC }
    }

    pub fn of(calendar: Calendar, zone: TimeZone) -> BusinessHours {
        let usable = calendar.weekend().len() < 7;
        BusinessHours { calendar: usable.then_some(calendar), zone }
    }

    pub fn after(&self, from: u64, span: u64) -> u64 {
        let plain = from.saturating_add(span);
        let Some(calendar) = &self.calendar else { return plain };
        let mut left = SignedDuration::from_millis(i64::try_from(span).unwrap_or(i64::MAX));
        let mut at = timestamp(from);
        for _ in 0..HORIZON_DAYS {
            let day = at.to_zoned(self.zone.clone()).date();
            let Some(next) = next_day(day, &self.zone) else { return plain };
            if calendar.is_business_day(day) {
                let room = next.duration_since(at);
                if left <= room {
                    return at.checked_add(left).map_or(plain, millis);
                }
                left -= room;
            }
            at = next;
        }
        plain
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::Weekday;
    use serde_json::json;

    use super::*;

    const HOUR: u64 = 3_600_000;

    fn at(text: &str) -> u64 {
        millis(text.parse().unwrap_or_else(|error| panic!("{text}: {error}")))
    }

    #[test]
    fn the_wall_clock_counts_every_hour() {
        assert_eq!(BusinessHours::wall().after(at("2026-11-27T10:00:00Z"), 24 * HOUR), at("2026-11-28T10:00:00Z"));
    }

    #[test]
    fn business_hours_skip_the_weekend_and_the_holidays() {
        let friday = at("2026-11-27T10:00:00Z");
        let plain = BusinessHours::of(Calendar::default(), TimeZone::UTC);
        assert_eq!(plain.after(friday, 24 * HOUR), at("2026-11-30T10:00:00Z"));
        assert_eq!(plain.after(friday, 4 * HOUR), at("2026-11-27T14:00:00Z"));
        assert_eq!(plain.after(at("2026-11-28T09:00:00Z"), HOUR), at("2026-11-30T01:00:00Z"));
        let declared = json!({ "holidays": [{ "date": "2026-11-30", "name": "a" }, { "date": "2026-12-01" }] });
        let off = BusinessHours::of(Calendar::declared(&declared).expect("calendar"), TimeZone::UTC);
        assert_eq!(off.after(friday, 24 * HOUR), at("2026-12-02T10:00:00Z"));
        let never = BusinessHours::of(Calendar::new(all()), TimeZone::UTC);
        assert_eq!(never.after(friday, HOUR), friday + HOUR);
    }

    fn all() -> [Weekday; 7] {
        [
            Weekday::Monday,
            Weekday::Tuesday,
            Weekday::Wednesday,
            Weekday::Thursday,
            Weekday::Friday,
            Weekday::Saturday,
            Weekday::Sunday,
        ]
    }

    #[test]
    fn the_day_turns_in_the_zone_of_the_calendar() {
        let late_friday = at("2026-11-28T02:00:00Z");
        let local = BusinessHours::of(Calendar::default(), TimeZone::fixed(jiff::tz::offset(-3)));
        assert_eq!(local.after(late_friday, HOUR), at("2026-11-28T03:00:00Z"));
        let utc = BusinessHours::of(Calendar::default(), TimeZone::UTC);
        assert_eq!(utc.after(late_friday, HOUR), at("2026-11-30T01:00:00Z"));
    }
}
