use std::collections::BTreeMap;

use jiff::ToSpan;
use jiff::civil::{Date, Weekday};
use serde_json::Value;

pub const HOLIDAYS: &str = "holidays";
pub const WEEKEND: &str = "weekend";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holiday {
    pub date: Date,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calendar {
    weekend: Vec<Weekday>,
    holidays: BTreeMap<Date, String>,
}

impl Default for Calendar {
    fn default() -> Self {
        Calendar::new([Weekday::Saturday, Weekday::Sunday])
    }
}

fn after(date: Date) -> Option<Date> {
    date.checked_add(1.day()).ok()
}

impl Calendar {
    pub fn new(weekend: impl IntoIterator<Item = Weekday>) -> Calendar {
        let mut days: Vec<Weekday> = Vec::new();
        for day in weekend {
            if !days.contains(&day) {
                days.push(day);
            }
        }
        Calendar { weekend: days, holidays: BTreeMap::new() }
    }

    pub fn with(mut self, holidays: impl IntoIterator<Item = Holiday>) -> Calendar {
        self.holidays.extend(holidays.into_iter().map(|holiday| (holiday.date, holiday.name)));
        self
    }

    pub fn weekend(&self) -> &[Weekday] {
        &self.weekend
    }

    pub fn holiday(&self, date: Date) -> Option<&str> {
        self.holidays.get(&date).map(String::as_str)
    }

    pub fn holidays(&self) -> impl Iterator<Item = Holiday> + '_ {
        self.holidays.iter().map(|(date, name)| Holiday { date: *date, name: name.clone() })
    }

    pub fn is_business_day(&self, date: Date) -> bool {
        !self.weekend.contains(&date.weekday()) && !self.holidays.contains_key(&date)
    }

    fn has_business_days(&self) -> bool {
        self.weekend.len() < 7
    }

    pub fn next_business_day(&self, date: Date) -> Option<Date> {
        if !self.has_business_days() {
            return None;
        }
        let mut at = date;
        for _ in 0..=self.holidays.len() + 7 {
            if self.is_business_day(at) {
                return Some(at);
            }
            at = after(at)?;
        }
        None
    }

    pub fn add_business_days(&self, date: Date, days: u32) -> Option<Date> {
        let mut at = self.next_business_day(date)?;
        for _ in 0..days {
            at = self.next_business_day(after(at)?)?;
        }
        Some(at)
    }

    pub fn business_days_between(&self, from: Date, to: Date) -> u32 {
        let mut count = 0;
        let mut at = from;
        while at < to {
            let Some(next) = after(at) else { break };
            at = next;
            if self.is_business_day(at) {
                count += 1;
            }
        }
        count
    }

    pub fn declared(answer: &Value) -> Result<Calendar, String> {
        let weekend = match answer.get(WEEKEND) {
            None | Some(Value::Null) => Calendar::default().weekend,
            Some(listed) => weekdays_of(listed)?,
        };
        Ok(Calendar::new(weekend).with(holidays_of(answer)?))
    }
}

fn weekdays_of(listed: &Value) -> Result<Vec<Weekday>, String> {
    let days = listed.as_array().ok_or_else(|| format!("`{WEEKEND}` is a list of ISO weekdays, got {listed}"))?;
    days.iter()
        .map(|day| {
            day.as_i64()
                .and_then(|number| i8::try_from(number).ok())
                .and_then(|number| Weekday::from_monday_one_offset(number).ok())
                .ok_or_else(|| format!("{day} is not an ISO weekday from 1 (Monday) to 7 (Sunday)"))
        })
        .collect()
}

pub fn holidays_of(answer: &Value) -> Result<Vec<Holiday>, String> {
    let listed = answer
        .get(HOLIDAYS)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("a calendar answers {{ {HOLIDAYS}: [{{ date, name }}] }}, got {answer}"))?;
    listed.iter().map(holiday_of).collect()
}

fn holiday_of(entry: &Value) -> Result<Holiday, String> {
    let text = entry["date"].as_str().ok_or_else(|| format!("a holiday has a date, got {entry}"))?;
    let date: Date = text.trim().parse().map_err(|_| format!("{text:?} is not a date like 2026-12-25"))?;
    let name = entry["name"].as_str().unwrap_or_default().trim().to_owned();
    Ok(Holiday { date, name })
}

#[cfg(test)]
mod tests;
