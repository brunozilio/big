use std::path::{Path, PathBuf};
use std::sync::Arc;

use orchestrator::{Config, Handle, Orchestrator, Resources};

pub struct Headless {
    handle: Handle,
    models: Vec<domain::ModelOption>,
}

impl std::fmt::Debug for Headless {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Headless").finish_non_exhaustive()
    }
}

impl Headless {
    pub async fn start(
        data: PathBuf,
        repo: PathBuf,
        watcher: app::Watcher,
    ) -> Result<Headless, String> {
        if crate::coordination::enabled()? {
            return Err("this instance shares an external database with others; run the workflow from the app".into());
        }
        let base = crate::boot::base(&data)?;
        let connectors = crate::boot::wired(&base).await?;
        let services = crate::boot::for_runs(&base, &connectors);
        let client = app::Client::builder().services(services.clone()).build().map_err(|error| error.to_string())?;
        let models = tokio::task::spawn_blocking(move || client.models()).await.map_err(|error| error.to_string())?;
        let engine = Arc::new(app::KeyedEngine::new(services).watched(watcher));
        let models = models.map_err(|error| error.to_string())?;
        engine.remember(models.clone());
        let config = Config::new(Arc::clone(&base.store), connectors, engine, data).in_repo(repo).focused();
        let handle = Orchestrator::start(config).map_err(|error| error.to_string())?;
        Ok(Headless { handle, models })
    }

    pub fn kernel(&self) -> &Orchestrator {
        &self.handle
    }

    pub fn model_id(&self, wanted: &str) -> Result<String, String> {
        model_id(&self.models, wanted)
    }
}

pub fn model_id(models: &[domain::ModelOption], wanted: &str) -> Result<String, String> {
    let found = models.iter().find(|model| model.is_named(wanted));
    found.map(|model| model.id.clone()).ok_or_else(|| format!("no connected provider serves `{wanted}`"))
}

pub fn content_agent(repo: &Path, name: &str) -> Option<domain::MainAgentSpec> {
    let found = Resources::standard(Some(repo)).agent(name)?;
    Some(domain::MainAgentSpec { name: name.to_owned(), definition: Some(found.text) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_found_by_its_bare_id_or_name_and_an_unknown_one_is_refused() {
        let models = [domain::ModelOption::new("a:one", "One"), domain::ModelOption::new("b:two", "Two")];
        assert_eq!(model_id(&models, "two").expect("bare"), "b:two");
        assert_eq!(model_id(&models, "One").expect("name"), "a:one");
        assert!(model_id(&models, "nope").is_err());
    }
}
