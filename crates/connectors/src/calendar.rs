use domain::calendar::Calendar;
use domain::connection::Connection;
use serde_json::{Value, json};

use crate::error::ActionError;
use crate::hub::Connectors;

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
        connection: &Connection,
        settings: &Value,
        from: &str,
        to: &str,
    ) -> Result<Calendar, ActionError> {
        let key = format!("{HOLIDAYS}:{}:{from}:{to}", connection.id);
        let answer = self.call(connection, settings, HOLIDAYS, &asked(from, to), &key).await?;
        calendar_of(&answer)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use domain::connection::{Capability, ConnectionId, ProviderKey};
    use jiff::civil::date;

    use super::*;
    use crate::clock::FixedClock;
    use crate::http::FakeHttp;
    use crate::oauth::{Grant, MemoryTokenStore, TokenKeeper, TokenStore};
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
    async fn a_connection_of_a_connector_that_declares_holidays_answers_the_calendar() {
        let root = tempfile::tempdir().expect("dir");
        let folder = root.path().join("connectors/days");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("index.ts"), SOURCE).expect("source");
        let provider = ScriptedProvider::load_in(Some(root.path()), "connectors/days/index.ts").expect("loads");
        let tokens = MemoryTokenStore::new();
        tokens.save(&ConnectionId::from("c1"), &Grant::bearer("tok")).await.expect("grant");
        let keeper = TokenKeeper::new(
            Arc::new(tokens),
            Arc::new(FakeHttp::new()),
            Arc::new(FixedClock::at_second(1)),
        );
        let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(provider)];
        let hub = Connectors::from_providers(providers, Arc::new(FakeHttp::new()), keeper);
        let of = |provider: &str| Connection {
            id: ConnectionId::from("c1"),
            provider: ProviderKey::from(provider),
            label: "Days".into(),
            account: String::new(),
            capabilities: vec![Capability::from(CAPABILITY)],
        };
        let calendar = hub.holidays(&of("days"), &json!({}), "2026-01-01", "2026-12-31").await.expect("calendar");
        assert_eq!(calendar.holiday(date(2026, 12, 25)), Some("Rest"));
        assert!(!calendar.is_business_day(date(2026, 12, 18)) && calendar.is_business_day(date(2026, 12, 20)));
        assert!(hub.holidays(&of("days"), &json!({}), "2026-12-31", "2026-01-01").await.is_err());
        assert!(hub.holidays(&of("gone"), &json!({}), "2026-01-01", "2026-12-31").await.is_err());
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
