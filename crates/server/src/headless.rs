use std::path::Path;

use orchestrator::Resources;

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
