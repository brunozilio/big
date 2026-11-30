use std::collections::BTreeSet;
use std::path::Path;

use domain::MainAgentSpec;

use super::app::{App, Msg};
use super::picker::{Picker, PickerKind};

pub const MAIN: &str = "default";
const FOLDER: &str = "agents";
const EXTENSIONS: [&str; 3] = [".ts", ".js", ".md"];

pub fn open(app: &mut App) {
    let cwd = app.cwd.clone();
    app.spawn(move |_| Msg::Agents(listed(&cwd)));
}

pub fn arrived(app: &mut App, agents: Vec<(String, String)>) {
    app.catalog.agents = std::iter::once((MAIN.to_owned(), "The main agent".to_owned())).chain(agents).collect();
    let current = app.session.agent().unwrap_or(MAIN);
    let cursor = app.catalog.agents.iter().position(|(name, _)| name == current).unwrap_or(0);
    app.overlays.picker = Some(Picker::new(PickerKind::Agent, "Agent", app.catalog.agents.clone(), cursor));
}

pub fn choose(app: &mut App, name: &str) {
    if name == MAIN {
        return app.take_agent(None);
    }
    let (cwd, name) = (app.cwd.clone(), name.to_owned());
    app.spawn(move |_| match server::content_agent(&cwd, &name) {
        Some(spec) => Msg::Agent(spec),
        None => Msg::Error(format!("There is no agent called {name}. /agent lists them.")),
    });
}

fn listed(cwd: &Path) -> Vec<(String, String)> {
    names(cwd)
        .into_iter()
        .filter_map(|name| server::content_agent(cwd, &name))
        .map(|spec| {
            let about = about(&spec);
            (spec.name, about)
        })
        .collect()
}

fn names(cwd: &Path) -> BTreeSet<String> {
    let folders = [Some(cwd.join(brand::DIR)), content::home()];
    let kept = folders.into_iter().flatten().filter_map(|folder| std::fs::read_dir(folder.join(FOLDER)).ok());
    let files =
        kept.flat_map(|entries| entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()));
    let shipped =
        content::paths().into_iter().filter_map(|path| path.strip_prefix(FOLDER)?.strip_prefix('/')).map(str::to_owned);
    files.chain(shipped).filter_map(|file| named(&file).map(str::to_owned)).collect()
}

fn named(file: &str) -> Option<&str> {
    let name = EXTENSIONS.iter().find_map(|extension| file.strip_suffix(extension))?;
    (!name.contains(['/', '.'])).then_some(name)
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
    fn an_agent_is_a_file_of_the_folder_and_its_description_is_read_from_the_top() {
        assert_eq!(named("explore.ts"), Some("explore"));
        assert_eq!(named("notes/inner.ts"), None);
        assert_eq!(named("explore.test.ts"), None);
        assert_eq!(named("README"), None);
        let definition = "---\nname: x\ndescription: \"Looks around\"\n---\nBody".to_owned();
        let spec = MainAgentSpec { name: "x".into(), definition: Some(definition) };
        assert_eq!(about(&spec), "Looks around");
        let header = "---\n{\"description\":\"Searches\"}\n---\nBody".to_owned();
        assert_eq!(about(&MainAgentSpec { name: "x".into(), definition: Some(header) }), "Searches");
        assert_eq!(about(&MainAgentSpec { name: "x".into(), definition: None }), "");
    }

    #[test]
    fn the_folder_s_own_agents_join_the_shipped_ones() {
        let folder = tempfile::tempdir().expect("folder");
        let own = folder.path().join(brand::DIR).join(FOLDER);
        std::fs::create_dir_all(&own).expect("dir");
        std::fs::write(own.join("mine.md"), "---\nname: mine\n---\nHi").expect("agent");
        assert!(names(folder.path()).contains("mine"));
    }
}
