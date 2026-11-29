use std::path::{Path, PathBuf};
use std::sync::Arc;

use orchestrator::{Config, Handle, Orchestrator, Resources};

pub struct Headless {
    handle: Handle,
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
        preferred: Option<&str>,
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
        engine.remember(first(models.map_err(|error| error.to_string())?, preferred)?);
        let config = Config::new(Arc::clone(&base.store), connectors, engine, data).in_repo(repo).focused();
        let handle = Orchestrator::start(config).map_err(|error| error.to_string())?;
        Ok(Headless { handle })
    }

    pub fn kernel(&self) -> &Orchestrator {
        &self.handle
    }
}

pub fn first(
    mut models: Vec<domain::ModelOption>,
    preferred: Option<&str>,
) -> Result<Vec<domain::ModelOption>, String> {
    let Some(wanted) = preferred else { return Ok(models) };
    let at = models.iter().position(|model| model.is_named(wanted));
    let at = at.ok_or_else(|| format!("no connected provider serves `{wanted}`"))?;
    let chosen = models.remove(at);
    models.insert(0, chosen);
    Ok(models)
}

pub fn content_agent(repo: &Path, name: &str) -> Option<domain::MainAgentSpec> {
    let found = Resources::standard(Some(repo)).agent(name)?;
    Some(domain::MainAgentSpec { name: name.to_owned(), definition: Some(found.text) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preferred_model_leads_the_run_and_an_unknown_one_is_refused() {
        let models = vec![domain::ModelOption::new("a:one", "One"), domain::ModelOption::new("b:two", "Two")];
        let ids = |models: Vec<domain::ModelOption>| models.into_iter().map(|model| model.id).collect::<Vec<_>>();
        assert_eq!(ids(first(models.clone(), Some("two")).expect("known")), ["b:two", "a:one"]);
        assert_eq!(ids(first(models.clone(), None).expect("kept")), ["a:one", "b:two"]);
        assert!(first(models, Some("nope")).is_err());
    }
}
