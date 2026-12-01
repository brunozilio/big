use std::path::Path;

use domain::MainAgentSpec;
use orchestrator::Resources;

use crate::headless::content_agent;

pub fn listed(folder: &Path) -> Vec<(String, String)> {
    let found = Resources::standard(Some(folder)).agents().into_iter();
    let specs = found.filter_map(|name| content_agent(folder, &name));
    specs
        .map(|spec| {
            let about = about(&spec);
            (spec.name, about)
        })
        .collect()
}

fn about(spec: &MainAgentSpec) -> String {
    let text = spec.definition.as_deref().unwrap_or_default();
    let front = text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---")).map_or("", |(front, _)| front);
    if let Ok(header) = serde_json::from_str::<serde_json::Value>(front) {
        return header["description"].as_str().unwrap_or_default().to_owned();
    }
    let described = front.lines().find_map(|line| line.strip_prefix("description:")).unwrap_or_default();
    described.trim().trim_matches(['"', '\'']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_s_description_is_read_from_the_top_of_its_file() {
        let definition = "---\nname: x\ndescription: \"Looks around\"\n---\nBody".to_owned();
        let spec = MainAgentSpec { name: "x".into(), definition: Some(definition) };
        assert_eq!(about(&spec), "Looks around");
        let header = "---\n{\"description\":\"Searches\"}\n---\nBody".to_owned();
        assert_eq!(about(&MainAgentSpec { name: "x".into(), definition: Some(header) }), "Searches");
        assert_eq!(about(&MainAgentSpec { name: "x".into(), definition: None }), "");
    }

    #[test]
    fn the_folder_s_own_agents_are_listed_and_their_tests_are_not() {
        let Ok(folder) = tempfile::tempdir() else { panic!("a folder") };
        let own = folder.path().join(brand::DIR).join("agents");
        assert!(std::fs::create_dir_all(&own).is_ok());
        for (file, text) in [("mine.md", "---\nname: mine\ndescription: Mine\n---\nHi"), ("mine.test.ts", "x"), ("README", "x")] {
            assert!(std::fs::write(own.join(file), text).is_ok());
        }
        let listed = listed(folder.path());
        assert!(listed.contains(&("mine".to_owned(), "Mine".to_owned())), "{listed:?}");
        assert!(!listed.iter().any(|(name, _)| name.contains('.') || name == "README"), "{listed:?}");
    }
}
