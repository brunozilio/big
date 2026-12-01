use std::path::PathBuf;

use domain::catalog::Listed;
use domain::provider::ModelProvider;
use domain::trace::{HistoryStamp, Record};
use domain::{EngineEvent, ModelOption, RunId};
use serde::{Deserialize, Serialize};

use crate::api::memory::MemoryApplied;
use crate::api::{ProviderEvent, RequestId};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum ServerEvent {
    Run { run: RunId, event: EngineEvent },
    Reply { id: RequestId, reply: Reply },
    Unsolicited(Unsolicited),
    Call { call: u64, tool: String, input: serde_json::Value },
    CallStopped { call: u64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Reply {
    Done,
    Models(Vec<ModelOption>),
    Sessions(Vec<Listed>),
    History(Vec<Record>),
    HistorySince { stamp: Option<HistoryStamp>, records: Option<Vec<Record>> },
    Providers(ProviderEvent),
    Skills(Vec<(String, String)>),
    Warmed(bool),
    Background(Vec<BackgroundJob>),
    Error { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJob {
    pub id: String,
    pub command: String,
    pub running: bool,
}

impl Reply {
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error { message: message.into() }
    }

    pub fn done_or(result: Result<(), String>) -> Self {
        match result {
            Ok(()) => Self::Done,
            Err(message) => Self::Error { message },
        }
    }

    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Providers(ProviderEvent::AuthorizeAt { .. }))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Unsolicited {
    MemoryApplied(MemoryApplied),
    MemoryFailed { path: PathBuf, message: String },
    CatalogFailed { provider: ModelProvider, message: String },
}

#[cfg(test)]
mod tests {
    use domain::provider::PortHolder;

    use crate::api::memory::MemoryListing;

    use super::*;

    fn provider_events() -> Vec<ProviderEvent> {
        let provider = ModelProvider::new("browser-sub");
        vec![
            ProviderEvent::Listed { providers: Vec::new() },
            ProviderEvent::AuthorizeAt { provider, url: "https://auth.test".into(), code: None },
            ProviderEvent::AuthorizeAt { provider, url: "https://auth.test".into(), code: Some("AB12".into()) },
            ProviderEvent::Failed { provider, message: "closed the tab".into() },
            ProviderEvent::PortBusy { provider, port: 49153, holder: None },
            ProviderEvent::PortBusy {
                provider,
                port: 49153,
                holder: Some(PortHolder { pid: 998, app: "other".into() }),
            },
        ]
    }

    fn replies() -> Vec<Reply> {
        let mut replies = vec![
            Reply::Done,
            Reply::Models(vec![ModelOption::new("m", "M")]),
            Reply::Sessions(Vec::new()),
            Reply::History(Vec::new()),
            Reply::HistorySince { stamp: Some(HistoryStamp { bytes: 1, modified_ns: 2 }), records: None },
            Reply::Skills(vec![("tidy".into(), "Tidies".into())]),
            Reply::Warmed(true),
            Reply::Background(vec![BackgroundJob { id: "bash_1".into(), command: "npm start".into(), running: true }]),
            Reply::error("could not save the settings"),
        ];
        replies.extend(provider_events().into_iter().map(Reply::Providers));
        replies
    }

    fn round_trip<T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
        let json = serde_json::to_string(value).expect("serialize");
        assert_eq!(&serde_json::from_str::<T>(&json).expect("deserialize"), value, "{json}");
    }

    #[test]
    fn every_provider_event_round_trips() {
        for event in provider_events() {
            round_trip(&event);
        }
    }

    #[test]
    fn every_server_event_round_trips() {
        let mut events = vec![
            ServerEvent::Call { call: 1, tool: "Read".into(), input: serde_json::json!({ "file_path": "a" }) },
            ServerEvent::CallStopped { call: 1 },
            ServerEvent::Run { run: RunId::new(), event: EngineEvent::TextDelta("hi".into()) },
            ServerEvent::Run { run: RunId::new(), event: EngineEvent::Cancelled },
            ServerEvent::Unsolicited(Unsolicited::MemoryApplied(MemoryApplied {
                added: 1,
                changed: 0,
                forgotten: 0,
                listing: MemoryListing { path: "/repo".into(), memories: Vec::new(), forgotten: Vec::new() },
            })),
            ServerEvent::Unsolicited(Unsolicited::MemoryFailed {
                path: "/repo".into(),
                message: "could not save memory".into(),
            }),
            ServerEvent::Unsolicited(Unsolicited::CatalogFailed {
                provider: ModelProvider::new("keyed"),
                message: "401".into(),
            }),
        ];
        events.extend(replies().into_iter().map(|reply| ServerEvent::Reply { id: RequestId(7), reply }));
        for event in events {
            round_trip(&event);
        }
    }

    #[test]
    fn a_reply_names_the_request_it_answers() {
        let json = serde_json::to_value(ServerEvent::Reply { id: RequestId(7), reply: Reply::Done }).expect("json");
        assert_eq!(json, serde_json::json!({ "type": "reply", "data": { "id": 7, "reply": { "type": "done" } } }));
    }

    #[test]
    fn only_progress_leaves_a_request_open() {
        let open: Vec<Reply> = replies().into_iter().filter(|reply| !reply.is_terminal()).collect();
        assert!(open.iter().all(|reply| matches!(reply, Reply::Providers(ProviderEvent::AuthorizeAt { .. }))));
        assert_eq!(open.len(), 2);
        assert!(Reply::done_or(Ok(())).is_terminal() && Reply::done_or(Err("no".into())).is_terminal());
    }
}
