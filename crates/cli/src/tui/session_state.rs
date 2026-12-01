use app::{Effort, Model, PermissionMode, Session};
use domain::MainAgentSpec;

pub struct SessionState {
    live: Option<Session>,
    pub window: Option<u64>,
    pub(super) wanted: Option<String>,
    pub(super) resume: Option<String>,
    agent: Option<MainAgentSpec>,
    mode: PermissionMode,
    effort: Effort,
}

impl SessionState {
    pub fn new(wanted: Option<String>, mode: Option<PermissionMode>, agent: Option<MainAgentSpec>) -> Self {
        Self { live: None, window: None, wanted, resume: None, agent, mode: mode.unwrap_or_default(), effort: Effort::Medium }
    }

    pub fn live(&self) -> Option<&Session> {
        self.live.as_ref()
    }

    pub fn is_some(&self) -> bool {
        self.live.is_some()
    }

    #[cfg(test)]
    pub fn id(&self) -> Option<app::SessionId> {
        self.live.as_ref().and_then(Session::id)
    }

    pub fn agent(&self) -> Option<&str> {
        self.agent.as_ref().map(|agent| agent.name.as_str())
    }

    pub fn set_agent(&mut self, agent: Option<MainAgentSpec>) {
        self.agent = agent;
        if let Some(session) = &mut self.live {
            session.set_agent(self.agent.clone());
        }
    }

    pub fn model(&self) -> Option<&Model> {
        self.live.as_ref().map(Session::model)
    }

    pub fn set_model(&mut self, model: Model) -> bool {
        self.window = None;
        match &mut self.live {
            Some(session) => {
                session.set_model(model);
                true
            }
            None => false,
        }
    }

    pub fn mode(&self) -> PermissionMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: PermissionMode) {
        self.mode = mode;
        if let Some(session) = &mut self.live {
            session.set_permission(mode);
        }
    }

    pub fn effort(&self) -> Effort {
        self.effort
    }

    pub fn efforts(&self) -> Vec<Effort> {
        let levels = self.model().map(app::efforts).unwrap_or_default();
        levels.into_iter().filter_map(Effort::named).collect()
    }

    pub fn set_effort(&mut self, effort: Effort) {
        self.effort = effort;
        if let Some(session) = &mut self.live {
            session.set_effort(effort);
        }
    }

    pub(super) fn adopt(&mut self, mut session: Session) {
        session.set_permission(self.mode);
        session.set_effort(self.effort);
        session.set_agent(self.agent.clone());
        self.live = Some(session);
    }
}

#[cfg(test)]
mod tests {
    use agent_engine::fake::FakeEngine;

    use super::*;

    fn session(data: &std::path::Path) -> Session {
        let model = Model::new("keyed:scripted", "Scripted");
        let engine = FakeEngine::new(vec![model.clone()], Vec::new());
        crate::tui::tests::client(&engine).session(data.to_owned(), model)
    }

    #[test]
    fn what_was_chosen_before_the_session_started_reaches_it_when_it_starts() {
        let data = tempfile::tempdir().expect("data");
        let mut state = SessionState::new(None, Some(PermissionMode::Plan), None);
        state.set_effort(Effort::High);
        assert!(!state.is_some() && state.id().is_none() && state.model().is_none());

        state.adopt(session(data.path()));
        let live = state.live().expect("a session");
        assert_eq!(live.permission_mode(), PermissionMode::Plan);
        assert_eq!(live.effort_level(), Effort::High);
    }

    #[test]
    fn a_choice_changed_later_reaches_the_live_session_at_once() {
        let data = tempfile::tempdir().expect("data");
        let mut state = SessionState::new(None, None, None);
        state.adopt(session(data.path()));
        state.set_mode(PermissionMode::Ask);
        state.set_effort(Effort::Low);
        let live = state.live().expect("a session");
        assert_eq!((state.mode(), live.permission_mode()), (PermissionMode::Ask, PermissionMode::Ask));
        assert_eq!((state.effort(), live.effort_level()), (Effort::Low, Effort::Low));
    }
}
