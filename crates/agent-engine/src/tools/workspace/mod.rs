mod anchors;
mod claims;
mod launcher;
mod models;
mod policy;
mod recall;
mod services;
mod starter;
#[cfg(test)]
mod tests;
mod tracking;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use domain::label::SessionReads;

pub use launcher::{Launch, Launcher, OnThisMachine};
pub use models::Models;
pub use policy::{Policy, env_secrets, personal, redactor};
pub use services::{ContextPointers, Network, Pointers, Services, WebSearcher};
pub use starter::Starter;
pub(crate) use tracking::Tracking;

#[derive(Debug)]
pub struct Workspace {
    pub cwd: PathBuf,
    pub stop: Arc<platform::Stop>,
    pub detach: Arc<AtomicBool>,
    pub credentials: domain::credentials::RunCredentials,
    pub environment: Vec<(String, String)>,
    pub prompt_context: Option<crate::prompt::Environment>,
    pub style_reminder: Option<String>,
    pub hooks: crate::hooks::Hooks,
    pub interceptors: crate::intercept::Interceptors,
    pub home: Option<PathBuf>,
    pub added_dirs: Vec<PathBuf>,
    pub read_dirs: Vec<PathBuf>,
    pub agent_name: String,
    pub observing: Option<domain::observer::Observing>,
    pub teammate: Option<crate::team::Me>,
    pub session_id: String,
    pub trace: Option<String>,
    pub owner: Option<String>,
    pub language: Option<domain::Language>,
    pub rules: Vec<crate::prompt::rules::Rule>,
    pub anchored_memories: Vec<domain::Memory>,
    pub worktree: Option<crate::agent_runtime::WorktreeState>,
    pub policy: Policy,
    pub models: Models,
    pub services: Services,
    pub(crate) tracking: Tracking,
}

impl Workspace {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            stop: Arc::default(),
            detach: Arc::default(),
            credentials: Default::default(),
            environment: Vec::new(),
            prompt_context: None,
            style_reminder: None,
            hooks: Default::default(),
            interceptors: Default::default(),
            home: None,
            added_dirs: Vec::new(),
            read_dirs: Vec::new(),
            agent_name: "main".into(),
            observing: None,
            teammate: None,
            session_id: uuid::Uuid::new_v4().to_string(),
            trace: None,
            owner: None,
            language: None,
            rules: Vec::new(),
            anchored_memories: Vec::new(),
            worktree: None,
            policy: Policy::default(),
            models: Models::default(),
            services: Services::default(),
            tracking: Tracking::default(),
        }
    }

    pub fn instructions_text(&self) -> String {
        self.prompt_context
            .iter()
            .flat_map(|context| &context.instructions)
            .map(|file| format!("Contents of {}:\n{}", file.path.display(), file.text.trim()))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub fn for_request(request: &domain::PromptRequest) -> Self {
        Self {
            credentials: domain::credentials::RunCredentials {
                reads: Some(
                    request.host.credentials.reads.clone().unwrap_or_else(|| SessionReads::of(&request.host.reads)),
                ),
                ..request.host.credentials.clone()
            },
            environment: request.host.environment.clone(),
            models: Models::new(request.session.model.clone()),
            owner: request.host.owner.clone(),
            language: request.session.language,
            ..Self::new(&request.session.cwd)
        }
    }

    pub fn fork(&self, stop: Arc<platform::Stop>) -> Self {
        Self {
            cwd: self.cwd.clone(),
            stop,
            detach: Arc::clone(&self.detach),
            credentials: self.credentials.clone(),
            environment: self.environment.clone(),
            prompt_context: self.prompt_context.clone(),
            style_reminder: None,
            hooks: self.hooks.clone(),
            interceptors: self.interceptors.clone(),
            home: self.home.clone(),
            added_dirs: self.added_dirs.clone(),
            read_dirs: self.read_dirs.clone(),
            agent_name: self.agent_name.clone(),
            observing: self.observing.as_ref().and_then(domain::observer::Observing::inherited),
            teammate: self.teammate.clone(),
            session_id: self.session_id.clone(),
            trace: self.trace.clone(),
            owner: self.owner.clone(),
            language: self.language,
            rules: self.rules.clone(),
            anchored_memories: self.anchored_memories.clone(),
            worktree: None,
            policy: self.policy.fork(),
            models: self.models.clone(),
            services: self.services.clone(),
            tracking: self.tracking.fork(),
        }
    }

    pub fn before_write(&self, path: &Path) -> Option<String> {
        let why = self.services.files.as_ref()?.before_write(path)?;
        Some(format!(
            "\n(/rewind cannot put back the earlier version of {}: {}; it stays as it is now if this turn is rewound)",
            path.display(),
            why.said()
        ))
    }

    pub fn rule_instructions(&self) -> String {
        self.tracking.rule_instructions(&self.rules)
    }

    pub fn resolve(&self, path: &str) -> PathBuf {
        if let Some(here) = crate::materials::local(self, path) {
            return here;
        }
        let path = Path::new(path);
        if path.is_absolute() { path.to_path_buf() } else { self.cwd.join(path) }
    }

    pub fn mark_read(&self, path: &Path) {
        self.tracking.mark_read(path);
    }

    pub fn mark_partly_read(&self, path: &Path) {
        self.tracking.mark_partly_read(path);
    }

    pub fn freshness(&self, path: &Path) -> crate::tools::read_files::Freshness {
        self.tracking.freshness(path)
    }

    pub fn forget_seen_files(&self) {
        self.tracking.forget_seen_files();
    }

    pub fn has_read(&self, path: &Path) -> bool {
        self.tracking.has_read(path)
    }
}
