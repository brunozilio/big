use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SCHEMA_VERSION: u32 = 1;
pub const KIND: &str = "routine";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Active,
    Fulfilled,
    Failed,
    Canceled,
    Updated,
}

impl Status {
    pub const ALL: [Status; 5] = [Status::Active, Status::Fulfilled, Status::Failed, Status::Canceled, Status::Updated];

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Active => "active",
            Status::Fulfilled => "fulfilled",
            Status::Failed => "failed",
            Status::Canceled => "canceled",
            Status::Updated => "updated",
        }
    }

    pub fn named(text: &str) -> Option<Status> {
        Status::ALL.into_iter().find(|status| status.as_str() == text.trim())
    }

    pub fn is_live(self) -> bool {
        self == Status::Active
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub person: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    #[serde(default = "first_schema")]
    pub schema_version: u32,
    pub id: String,
    pub version: u32,
    pub status: Status,
    pub owner: String,
    #[serde(default)]
    pub title: String,
    pub workflow: String,
    #[serde(default)]
    pub input: Value,
    pub cron: String,
    pub zone: String,
    #[serde(default)]
    pub from: Option<i64>,
    #[serde(default)]
    pub until: Option<i64>,
    pub target: Target,
    #[serde(default)]
    pub business_days: bool,
    #[serde(default)]
    pub calendar: Option<String>,
    #[serde(default)]
    pub starter: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    pub created: i64,
    pub at: i64,
}

fn first_schema() -> u32 {
    SCHEMA_VERSION
}

impl Routine {
    pub fn read(value: Value) -> Result<Routine, String> {
        let schema = value.get("schemaVersion").and_then(Value::as_u64).unwrap_or(u64::from(SCHEMA_VERSION));
        if schema > u64::from(SCHEMA_VERSION) {
            return Err(format!("the routine was written by schema {schema}, newer than {SCHEMA_VERSION}"));
        }
        let mut routine: Routine = serde_json::from_value(value).map_err(|error| error.to_string())?;
        routine.schema_version = SCHEMA_VERSION;
        Ok(routine)
    }

    pub fn in_force(&self, at: i64) -> bool {
        self.from.is_none_or(|from| at >= from) && self.until.is_none_or(|until| at <= until)
    }

    pub fn expired(&self, now: i64) -> bool {
        self.until.is_some_and(|until| now > until)
    }

    pub fn window_error(&self) -> Option<String> {
        match (self.from, self.until) {
            (Some(from), Some(until)) if until < from => Some("the routine ends before it starts".to_owned()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
