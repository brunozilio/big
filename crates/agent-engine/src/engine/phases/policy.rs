use std::path::Path;
use std::sync::Arc;

use brand::features as flags;
use domain::features::on;
use domain::model_roles::ModelRoles;
use domain::redact::Redactor;
use domain::{PromptRequest, SessionId};

use super::equip::{Equipped, MainAgent, Toolbox};
use crate::brief::Brief;
use crate::engine::job::Job;
use crate::engine::roles;
use crate::engine::stop::Stop;
use crate::prompt::settings::Settings;
use crate::tools::{self, Policy, Workspace};

pub(in crate::engine) struct Governed {
    pub(in crate::engine) workspace: Workspace,
    pub(in crate::engine) toolbox: Toolbox,
    pub(in crate::engine) main: MainAgent,
    pub(in crate::engine) roles: ModelRoles,
}

impl Job {
    pub(in crate::engine) fn apply_policy(
        &mut self,
        equipped: Equipped,
        brief: &Brief,
        session: &SessionId,
    ) -> Result<Governed, Stop> {
        let settings = &brief.settings;
        let Equipped { mut workspace, mut toolbox, main } = equipped;
        workspace.policy = flagged(settings, &workspace.cwd, &self.redactor);
        workspace.models.escalation.clone_from(&settings.escalation);
        self.request.policy.budgets = budgets(&self.request);
        workspace.services.files = Some(Arc::default());
        let roles = roles::merged(&self.request.session.roles, settings);
        workspace.session_id.clone_from(&session.0);
        crate::plugins::equip(&self.plugins, &settings.plugin_settings, &mut workspace);
        toolbox.tools.retain(|tool| tool.offered(&workspace));
        workspace.agent_name = main.name().into();
        let exposed = &mut workspace.credentials.exposed;
        exposed.get_or_insert_with(|| crate::labels::exposed(&session.0));
        workspace.anchored_memories = anchored(&self.request);
        workspace.hooks = settings.hooks.clone();
        workspace.interceptors = settings.interceptors.clone();
        Ok(Governed { workspace, toolbox, main, roles })
    }
}

pub(in crate::engine) fn flagged(settings: &Settings, cwd: &Path, redactor: &Arc<Redactor>) -> Policy {
    Policy {
        scripts: settings.scripts,
        redact: on(flags::REDACT_SECRETS.get()).then(|| Arc::new(tools::env_secrets(cwd))),
        redactor: Arc::clone(redactor),
        escalation: on(flags::ESCALATION.get()),
        follow_through: on(flags::FOLLOW_THROUGH.get()),
        affected_tests: on(flags::AFFECTED_TESTS.get()),
        session_claims: on(flags::SESSION_CLAIMS.get()),
        load_on_call: on(flags::LOAD_ON_CALL.get()),
        code_mode: domain::code_mode::Mode::configured(),
        web: domain::web_reading::WebReading::configured(),
        output: domain::output::Shaping::configured(),
        bash_output: settings.bash_output,
        ..Policy::default()
    }
}

pub(in crate::engine) fn budgets(request: &PromptRequest) -> Vec<domain::budget::Budget> {
    if on(flags::BUDGET.get()) { request.policy.budgets.clone() } else { Vec::new() }
}

pub(in crate::engine) fn anchored(request: &PromptRequest) -> Vec<domain::Memory> {
    request
        .host
        .memory
        .as_ref()
        .filter(|brief| brief.anchors && on(flags::MEMORY_ANCHORS.get()))
        .map(|brief| brief.anchored.clone())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
