use std::sync::Arc;

use domain::SessionId;
use domain::trace::RunInfo;

use super::equip::{MainAgent, Toolbox};
use super::runtime::{Runtime, SessionWorktree};
use crate::agent::Agent;
use crate::agent_runtime::Setup;
use crate::brief::Brief;
use crate::engine::MAX_OUTPUT;
use crate::engine::date::{time_zone, today};
use crate::engine::job::Job;
use crate::engine::stop::Stop;
use crate::model::TurnRequest;
use crate::prompt::{self, Environment};
use crate::tools::{self, Workspace};

pub(super) struct Framed {
    pub(super) workspace: Workspace,
    pub(super) toolbox: Toolbox,
    pub(super) main: MainAgent,
    pub(super) worktree: SessionWorktree,
    pub(super) template: TurnRequest,
}

impl Job {
    pub(super) fn frame(&self, runtime: Runtime, brief: &Brief, session: &SessionId) -> Result<Framed, Stop> {
        let Runtime { mut workspace, mut toolbox, main, worktree } = runtime;
        workspace.trace = Some(uuid::Uuid::new_v4().simple().to_string());
        let setup = &worktree.lease.setup;
        let environment = self.environment(&workspace, &toolbox, setup, brief, session);
        let style = self.request.session.output_style.as_deref().and_then(prompt::output_style::find);
        workspace.style_reminder = style.as_ref().and_then(|style| style.turn_reminder.clone());
        let mut appended = style.map(|style| style.system()).unwrap_or_default();
        appended.push_str(&self.extra_instructions(&main, setup, &toolbox, &workspace, &brief.skills)?);
        let system = prompt::system(&Environment { appended, ..environment.clone() });
        workspace.prompt_context = Some(environment);
        let offered = Agent::specs(&toolbox.tools).into_iter().filter(|spec| main.config.allows(&spec.name)).collect();
        let declared: Vec<String> =
            toolbox.tools.iter().filter(|tool| tool.deferrable()).map(|tool| tool.spec().name).collect();
        let (mut offered, deferred) = tools::tool_search::defer_declared(offered, &declared);
        if let Some(deferred) = deferred {
            workspace.services.deferred = Some(Arc::new(deferred));
            let present: Vec<String> = toolbox.tools.iter().map(|tool| tool.spec().name).collect();
            let now_offered: Vec<_> = tools::script_tool::builtin()
                .into_iter()
                .filter(|script| !present.contains(&script.spec.name) && tools::Tool::offered(script, &workspace))
                .collect();
            offered.extend(now_offered.iter().map(|script| script.spec.clone()));
            toolbox.tools.extend(now_offered.into_iter().map(|script| Box::new(script) as Box<dyn tools::Tool>));
        }
        let late = tools::late::LateTools::after(&toolbox.tools, main.config.clone());
        workspace.services.late = Some(Arc::new(late));
        let template = TurnRequest {
            model: self.request.session.model.id.clone(),
            system,
            messages: Vec::new(),
            tools: offered,
            effort: self.request.session.effort,
            max_tokens: MAX_OUTPUT,
            intent: crate::model::Intent::SESSION,
        };
        Ok(Framed { workspace, toolbox, main, worktree, template })
    }

    fn environment(
        &self,
        workspace: &Workspace,
        toolbox: &Toolbox,
        setup: &Setup,
        brief: &Brief,
        session: &SessionId,
    ) -> Environment {
        let moved_to = setup.context.as_ref();
        let git = moved_to.and_then(|context| context.git.clone()).or_else(|| brief.git.clone());
        let snapshot = self.session_snapshot(session, || prompt::Snapshot {
            date: today(),
            time_zone: time_zone(),
            git,
            top_level: prompt::top_level(&workspace.cwd),
        });
        if let Some(recorder) = &self.recorder {
            let run = self.run_info(&workspace.cwd, snapshot.git.as_ref());
            recorder.opened(RunInfo { trace: workspace.trace.clone(), ..run });
        }
        Environment {
            cwd: workspace.cwd.clone(),
            added_dirs: workspace.added_dirs.clone(),
            platform: prompt::platform(),
            date: snapshot.date,
            time_zone: snapshot.time_zone,
            top_level: snapshot.top_level,
            model: self.request.session.model.label.clone(),
            declared: workspace.services.plugins.as_ref().map(|session| session.lines.clone()).unwrap_or_default(),
            git: snapshot.git,
            instructions: moved_to.map_or_else(|| brief.instructions.clone(), |context| context.instructions.clone()),
            tools: toolbox.tools.iter().map(|tool| tool.spec().name).collect(),
            skills: tools::skill::listing(&brief.skills),
            mcp_instructions: toolbox
                .servers
                .iter()
                .filter_map(|server| {
                    server.instructions().map(|text| prompt::McpInstructions::of(server.name(), &text))
                })
                .collect(),
            language: self.request.session.language.map(|language| language.prompt_name().to_owned()),
            appended: String::new(),
        }
    }

    fn extra_instructions(
        &self,
        main: &MainAgent,
        setup: &Setup,
        toolbox: &Toolbox,
        workspace: &Workspace,
        known: &[tools::skill::FoundSkill],
    ) -> Result<String, Stop> {
        let mut extra = String::new();
        if let Some(agent) = &main.found {
            extra.push_str(&format!("\n\n# Agent instructions ({})\n{}", agent.name, agent.instructions));
        }
        if let Some(appended) = self.request.session.append_system.as_deref().filter(|text| !text.trim().is_empty()) {
            extra.push_str(&format!("\n\n{}", appended.trim()));
        }
        if let Some(format) = self.request.host.memory.as_ref().and_then(domain::MemoryBrief::edits_format) {
            extra.push_str(&format!("\n\n{format}"));
        }
        if let Some(dir) = &setup.memory_dir {
            extra.push_str(&format!(
                "\n\n# Persistent agent memory\nRead and update MEMORY.md in {}. Keep its index under 200 lines and 25 KB.\n{}",
                dir.display(),
                setup.memory
            ));
        }
        let tool = toolbox.tools.iter().find(|tool| tool.spec().name == crate::tools::names::SKILL);
        for skill in &main.config.skills {
            let Some(tool) = tool else { return Err(Stop::failed("Configured agent requires the Skill tool")) };
            extra.push_str(&preloaded(tool.skills(), skill, workspace)?);
        }
        let found = tool.map_or(known, |tool| tool.skills());
        for skill in self.request.session.skills.iter().filter(|skill| !main.config.skills.contains(skill)) {
            match preloaded(found, skill, workspace) {
                Ok(text) => extra.push_str(&text),
                Err(_) => {
                    tracing::warn!(%skill, "a skill the request requires is not available; the run goes on without it")
                }
            }
        }
        Ok(extra)
    }
}

fn preloaded(skills: &[tools::skill::FoundSkill], name: &str, workspace: &Workspace) -> Result<String, Stop> {
    let loaded = tools::skill::preloaded(skills, name, workspace);
    if loaded.is_error {
        return Err(Stop::failed(loaded.content));
    }
    Ok(format!("\n\n# Preloaded skill\n{}", loaded.content))
}
