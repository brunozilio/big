use std::path::Path;

use agent_engine::brief::Brief;
use domain::request::Folder;

use crate::{Client, Error};

impl Client {
    pub fn skills(&self, cwd: &Path) -> Result<Vec<(String, String)>, Error> {
        let home = self.services.home();
        let extensions = self.services.extensions.host(cwd, home.as_deref());
        let brief = Brief::load(Folder::at(cwd, &extensions)).map_err(|error| Error::Backend(error.to_string()))?;
        Ok(brief.skills.into_iter().map(|skill| (skill.name, skill.description)).collect())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use agent_engine::fake::FakeEngine;

    use super::*;
    use crate::LocalServices;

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
