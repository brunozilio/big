use std::path::Path;
use std::time::Duration;

use domain::ModelOption;

use crate::api::{ClientCommand, Reply};
use crate::{Error, Link};

const WARMS_WITHIN: Duration = Duration::from_secs(1800);

impl Link {
    pub fn skills(&self, cwd: &Path) -> Result<Vec<(String, String)>, Error> {
        self.dispatcher.call(ClientCommand::Skills { cwd: cwd.to_path_buf() }, |reply| match reply {
            Reply::Skills(skills) => Some(Ok(skills)),
            _ => None,
        })
    }

    pub fn warm(&self, model: &ModelOption) -> Result<bool, Error> {
        self.dispatcher.flow(ClientCommand::Warm { model: model.clone() }, WARMS_WITHIN, |reply| match reply {
            Reply::Warmed(warmed) => Some(Ok(warmed)),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use agent_engine::fake::FakeEngine;

    use crate::{Client, LocalServices};

    #[test]
    fn the_skills_of_the_folder_are_listed_with_what_they_do() {
        let folder = tempfile::tempdir().expect("folder");
        let skill = folder.path().join(brand::DIR).join("skills").join("tidy-notes");
        std::fs::create_dir_all(&skill).expect("dir");
        std::fs::write(skill.join("SKILL.md"), "---\nname: tidy-notes\ndescription: Tidies notes\n---\nTidy.").expect("skill");
        let services = LocalServices::with_engine(Arc::new(FakeEngine::new(Vec::new(), Vec::new())));
        let client = Client::builder().services(services).build().expect("client");
        let skills = client.skills(folder.path()).expect("skills");
        assert!(skills.contains(&("tidy-notes".into(), "Tidies notes".into())), "{skills:?}");
    }
}
