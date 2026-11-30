use domain::principal::OWNER_FIELD;
use jiff::Zoned;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde_json::{Map, Value};

use super::{Cron, KIND};

const KNOWN: [&str; 9] =
    ["cron", "zone", "title", "label", "applications", "from", "until", "input", "businessDays"];

const ADDED: [&str; 4] = ["from", "until", "input", "businessDays"];

const TYPO: usize = 2;

pub const HOST_SET: [&str; 12] = [
    "title",
    "application",
    OWNER_FIELD,
    "creator",
    KIND,
    "sources",
    "attachments",
    "git",
    "generation",
    "factory",
    "event",
    crate::application::TARGETED,
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Options {
    pub from: Option<Date>,
    pub until: Option<Date>,
    pub input: Map<String, Value>,
    pub business_days: bool,
}

fn day(filter: &Value, name: &str) -> Result<Option<Date>, String> {
    let value = &filter[name];
    if value.is_null() {
        return Ok(None);
    }
    let wrong = || format!("{name} is a date like 2026-12-31, got {value}");
    let text = value.as_str().filter(|text| text.len() == "2026-12-31".len()).ok_or_else(wrong)?;
    text.parse().map(Some).map_err(|_| wrong())
}

fn unknown(name: &str) -> String {
    let closest = domain::command::nearest(name, KNOWN)
        .filter(|known| domain::command::distance(name, known) <= TYPO);
    match closest {
        Some(closest) => format!("a schedule has no {name}; the closest is {closest}"),
        None => format!("a schedule has no {name}; it takes {}", KNOWN.join(", ")),
    }
}

fn input(filter: &Value) -> Result<Map<String, Value>, String> {
    match &filter["input"] {
        Value::Null => Ok(Map::new()),
        Value::Object(fields) => match fields.keys().find(|name| HOST_SET.contains(&name.as_str())) {
            Some(name) => Err(format!("input cannot set {name}: it is filled when the schedule fires")),
            None => Ok(fields.clone()),
        },
        other => Err(format!("input is an object, got {other}")),
    }
}

fn business_days(filter: &Value) -> Result<bool, String> {
    match &filter["businessDays"] {
        Value::Null => Ok(false),
        Value::Bool(only) => Ok(*only),
        other => Err(format!("businessDays is true or false, got {other}")),
    }
}

fn clock(filter: &Value) -> Result<(), String> {
    Cron::parse(filter["cron"].as_str().unwrap_or_default()).map_err(|why| format!("cron: {why}"))?;
    match &filter["zone"] {
        Value::Null => Ok(()),
        Value::String(zone) if zone.is_empty() || TimeZone::get(zone).is_ok() => Ok(()),
        other => Err(format!("{other} is not a time zone")),
    }
}

impl Options {
    pub fn read(filter: &Value) -> Result<Options, String> {
        let Some(fields) = filter.as_object() else { return Ok(Options::default()) };
        if let Some(name) = fields.keys().find(|name| !KNOWN.contains(&name.as_str())) {
            return Err(unknown(name));
        }
        if !ADDED.iter().any(|name| fields.contains_key(*name)) {
            return Ok(Options::default());
        }
        clock(filter)?;
        let (from, until) = (day(filter, "from")?, day(filter, "until")?);
        if let (Some(from), Some(until)) = (from, until)
            && until < from
        {
            return Err(format!("until ({until}) is before from ({from})"));
        }
        Ok(Options { from, until, input: input(filter)?, business_days: business_days(filter)? })
    }

    pub fn in_force(&self, slot: &Zoned) -> bool {
        let day = slot.date();
        self.from.is_none_or(|from| day >= from) && self.until.is_none_or(|until| day <= until)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const CRON: &str = "0 9 * * *";

    fn read(more: &Value) -> Result<Options, String> {
        let mut filter = json!({ "cron": CRON, "zone": "America/Sao_Paulo" });
        for (name, value) in more.as_object().expect("object") {
            filter[name] = value.clone();
        }
        Options::read(&filter)
    }

    #[test]
    fn a_schedule_without_the_new_options_is_read_as_it_always_was() {
        assert_eq!(Options::read(&Value::Null), Ok(Options::default()));
        assert_eq!(read(&json!({ "title": "x", "label": "forge", "applications": "security" })), Ok(Options::default()));
        assert_eq!(Options::read(&json!({ "cron": "0 9 *", "zone": "Nowhere/Land" })), Ok(Options::default()));
    }

    #[test]
    fn the_window_is_made_of_whole_days() {
        let options = read(&json!({ "from": "2026-12-01", "until": "2026-12-31" })).expect("read");
        assert_eq!((options.from, options.until), ("2026-12-01".parse().ok(), "2026-12-31".parse().ok()));
        assert_eq!(read(&json!({ "from": "2026-12-01", "until": "2026-12-01" })).map(|found| found.business_days), Ok(false));
        assert!(read(&json!({ "until": null, "businessDays": true })).is_ok_and(|found| found.business_days));
    }

    #[test]
    fn what_a_schedule_does_not_understand_is_refused_with_the_reason() {
        let why = |more: Value| read(&more).expect_err("refused");
        assert_eq!(why(json!({ "untill": "2026-12-01" })), "a schedule has no untill; the closest is until");
        assert!(why(json!({ "holidays": true })).starts_with("a schedule has no holidays; it takes cron, zone"));
        for wrong in [json!("01/12/2026"), json!("2026-02-30"), json!("2026-12-01T09:00"), json!(5), json!(true)] {
            assert!(why(json!({ "from": wrong })).starts_with("from is a date like 2026-12-31"), "{wrong}");
        }
        let backwards = why(json!({ "from": "2026-12-02", "until": "2026-12-01" }));
        assert_eq!(backwards, "until (2026-12-01) is before from (2026-12-02)");
        assert!(why(json!({ "businessDays": "yes" })).starts_with("businessDays is true or false"));
        assert!(why(json!({ "input": [1] })).starts_with("input is an object"));
        assert!(why(json!({ "businessDays": true, "zone": "Nowhere/Land" })).contains("is not a time zone"));
        assert!(why(json!({ "businessDays": true, "cron": "0 9 *" })).starts_with("cron: "));
    }

    #[test]
    fn the_input_may_not_set_what_the_host_fills() {
        let kept = read(&json!({ "input": { "text": "Close the week", "model": "small" } })).expect("read").input;
        assert_eq!(Value::Object(kept), json!({ "text": "Close the week", "model": "small" }));
        for name in HOST_SET {
            let why = read(&json!({ "input": { name: 1 } })).expect_err("refused");
            assert_eq!(why, format!("input cannot set {name}: it is filled when the schedule fires"));
        }
    }
}
