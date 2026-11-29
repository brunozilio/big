use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailureKind {
    UsageLimit { resets_at: Option<i64> },
    Budget { scope: crate::quota::Scope, limit_micros: u64, counted_micros: u64, resets_at: Option<i64> },
    Unavailable,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFailure {
    pub kind: FailureKind,
    pub message: String,
}

impl RunFailure {
    pub fn other(message: impl Into<String>) -> Self {
        Self { kind: FailureKind::Other, message: message.into() }
    }

    pub fn events(self) -> [crate::EngineEvent; 2] {
        [crate::EngineEvent::Failure(self.kind), crate::EngineEvent::Failed(self.message)]
    }
}

impl std::fmt::Display for RunFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_failure_leaves_a_run_as_its_kind_then_its_message() {
        let failure = RunFailure { kind: FailureKind::Unavailable, message: "overloaded".into() };
        assert_eq!(failure.to_string(), "overloaded");
        assert_eq!(
            failure.events(),
            [crate::EngineEvent::Failure(FailureKind::Unavailable), crate::EngineEvent::Failed("overloaded".into())]
        );
        assert_eq!(RunFailure::other("boom").kind, FailureKind::Other);
    }
}
