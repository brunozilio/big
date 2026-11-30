use domain::calendar::Calendar;
use domain::connection::{Connection, ConnectionId, ProviderKey};
use serde_json::{Value, json};

use crate::error::ActionError;
use crate::hub::Connectors;
use crate::limiter::Metered;
use crate::provider::Credentials;

pub const CAPABILITY: &str = "calendar";
pub const HOLIDAYS: &str = "calendar.holidays";

pub fn asked(from: &str, to: &str) -> Value {
    json!({ "from": from, "to": to })
}

pub fn calendar_of(answer: &Value) -> Result<Calendar, ActionError> {
    Calendar::declared(answer).map_err(ActionError::decode)
}

impl Connectors {
    pub async fn holidays(
        &self,
        key: &ProviderKey,
        bound: Option<(&Connection, &Value)>,
        from: &str,
        to: &str,
    ) -> Result<Calendar, ActionError> {
        let args = asked(from, to);
        let idempotency_key = format!("{HOLIDAYS}:{key}:{from}:{to}");
        if let Some((connection, settings)) = bound {
            let answer = self.call(connection, settings, HOLIDAYS, &args, &idempotency_key).await?;
            return calendar_of(&answer);
        }
        let entry = self.entry(key)?;
        let id = ConnectionId::from(key.as_str());
        let creds = Credentials::new(&id, "", json!({}));
        let metered = Metered { inner: self.http(), limiter: self.limiter(), connection: &id };
        let answer = entry.provider.call(&metered, &creds, HOLIDAYS, &args, &idempotency_key).await?;
        calendar_of(&answer)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use jiff::civil::date;

    use super::*;
    use crate::clock::FixedClock;
    use crate::http::FakeHttp;
    use crate::oauth::{MemoryTokenStore, TokenKeeper};
    use crate::provider::Provider;
    use crate::scripted::ScriptedProvider;

    const SOURCE: &str = r#"import { calendar } from "sdk/connectors/contracts.ts";
export function provider() {
  return { schema_version: 2, key: "days", name: "Days", capabilities: ["calendar"], auth: { kind: "token", fields: [], form: "bearer" }, actions: calendar() };
}
export function call({ args }) {
  if (args.to < args.from) throw { class: { kind: "permanent" }, message: "the span is backwards" };
  return { holidays: [{ date: "2026-12-25", name: "Rest" }], weekend: [5, 6] };
}
export function accounts() { return []; }
"#;

    #[tokio::test]
    async fn a_connector_that_declares_holidays_is_asked_without_a_connection() {
        let root = tempfile::tempdir().expect("dir");
        let folder = root.path().join("connectors/days");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("index.ts"), SOURCE).expect("source");
        let provider = ScriptedProvider::load_in(Some(root.path()), "connectors/days/index.ts").expect("loads");
        let keeper = TokenKeeper::new(
            Arc::new(MemoryTokenStore::new()),
            Arc::new(FakeHttp::new()),
            Arc::new(FixedClock::at_second(1)),
        );
        let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(provider)];
        let hub = Connectors::from_providers(providers, Arc::new(FakeHttp::new()), keeper);
        let key = ProviderKey::from("days");
        let calendar = hub.holidays(&key, None, "2026-01-01", "2026-12-31").await.expect("calendar");
        assert_eq!(calendar.holiday(date(2026, 12, 25)), Some("Rest"));
        assert!(!calendar.is_business_day(date(2026, 12, 18)) && calendar.is_business_day(date(2026, 12, 20)));
        assert!(hub.holidays(&key, None, "2026-12-31", "2026-01-01").await.is_err());
        assert!(hub.holidays(&ProviderKey::from("gone"), None, "2026-01-01", "2026-12-31").await.is_err());
    }

    #[test]
    fn the_answer_of_the_connector_becomes_a_calendar() {
        let answer = json!({ "holidays": [{ "date": "2026-12-25", "name": "Natal" }] });
        let calendar = calendar_of(&answer).expect("calendar");
        assert!(!calendar.is_business_day(date(2026, 12, 25)));
        assert!(calendar_of(&json!({ "days": [] })).is_err());
        assert_eq!(asked("2026-01-01", "2026-12-31"), json!({ "from": "2026-01-01", "to": "2026-12-31" }));
    }
}
