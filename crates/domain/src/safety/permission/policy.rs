use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lasting {
    Refused,
    Forever,
    For(u64),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsentPolicy {
    always: Option<u64>,
    tools: Vec<(String, Option<u64>)>,
    refusing: bool,
}

impl ConsentPolicy {
    pub fn of(value: Option<Value>) -> Self {
        let Some(value) = value else { return Self::default() };
        let seconds = |value: &Value| match value {
            Value::Null => Some(None),
            other => other.as_u64().filter(|seconds| *seconds > 0).map(Some),
        };
        let always = seconds(&value["always"]);
        let tools: Option<Vec<(String, Option<u64>)>> = match &value["tools"] {
            Value::Null => Some(Vec::new()),
            Value::Object(tools) => {
                tools.iter().map(|(pattern, ttl)| seconds(ttl).map(|ttl| (pattern.trim().to_owned(), ttl))).collect()
            }
            _ => None,
        };
        match (always, tools) {
            (Some(always), Some(tools)) => Self { always, tools, refusing: false },
            _ => Self::refusing(),
        }
    }

    pub fn refusing() -> Self {
        Self { refusing: true, ..Self::default() }
    }

    pub fn always(&self, tool: &str) -> Lasting {
        if self.refusing {
            return Lasting::Refused;
        }
        let named = self.tools.iter().filter(|(pattern, _)| fits(pattern, tool)).map(|(_, ttl)| *ttl).next();
        match named.unwrap_or(self.always) {
            Some(seconds) => Lasting::For(seconds),
            None => Lasting::Forever,
        }
    }
}

fn fits(pattern: &str, tool: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => tool.starts_with(prefix),
        None => pattern == tool,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const DAY: u64 = 24 * 60 * 60;

    #[test]
    fn the_policy_sets_the_longest_always_and_closes_when_broken() {
        let policy =
            ConsentPolicy::of(Some(json!({ "always": 30 * DAY, "tools": { "mcp__c__*": DAY, "Bash": null } })));
        assert_eq!(policy.always("mcp__c__x_tracker_comment"), Lasting::For(DAY));
        assert_eq!(policy.always("Bash"), Lasting::Forever);
        assert_eq!(policy.always("WebFetch"), Lasting::For(30 * DAY));
        assert_eq!(ConsentPolicy::of(None).always("Bash"), Lasting::Forever);
        assert_eq!(ConsentPolicy::of(Some(json!({ "always": "soon" }))).always("Bash"), Lasting::Refused);
        assert_eq!(ConsentPolicy::of(Some(json!({ "always": 0 }))).always("Bash"), Lasting::Refused);
    }
}
