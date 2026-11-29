use std::path::Path;
use std::sync::Arc;

use domain::{PromptRequest, RunId};

use crate::features::context::{Context, Finish};

pub fn prepare(context: &Context<'_>, _run: RunId, mut request: PromptRequest) -> (PromptRequest, Option<Finish>) {
    let optimizing = request.host.memory.as_ref().is_some_and(|brief| brief.optimizing);
    if optimizing || request.session.command.is_some() || request.prompt.text.trim().is_empty() {
        return (request, None);
    }
    request.host.pointers = found(context.services.home().as_deref(), &request.session.cwd, &request.prompt.text);
    (request, None)
}

fn found(home: Option<&Path>, project: &Path, prompt: &str) -> Option<String> {
    if home == Some(project) {
        return None;
    }
    agent_engine::tools::context_pointers::found(project, prompt)
}

pub struct ContentPointers {
    pub homes: Arc<dyn crate::Homes>,
}

impl agent_engine::tools::Pointers for ContentPointers {
    fn pointers(&self, project: &Path, prompt: &str) -> Option<String> {
        found(self.homes.home().as_deref(), project, prompt)
    }
}

#[cfg(test)]
mod tests {
    use domain::ModelOption;

    use super::*;
    use crate::features::context::testing;

    #[test]
    fn the_owner_s_home_folder_gets_no_pointers() {
        let home = tempfile::tempdir().expect("home");
        assert_eq!(found(Some(home.path()), home.path(), "anything at all"), None);
    }

    #[test]
    fn a_prompt_carries_only_what_the_declared_pointers_return() {
        let dir = tempfile::tempdir().expect("dir");
        let data = tempfile::tempdir().expect("data");
        let services = testing::services(Some(data.path()));
        let request = PromptRequest::plain(dir.path().into(), "speed up the loop", ModelOption::new("m", "M"));
        let expected = agent_engine::tools::context_pointers::found(dir.path(), "speed up the loop");

        let (prepared, finish) = testing::with(&services, |context| prepare(context, RunId::new(), request));

        assert!(finish.is_none());
        assert_eq!(prepared.host.pointers, expected);
    }
}
