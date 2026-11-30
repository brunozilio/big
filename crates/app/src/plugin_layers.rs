use std::path::Path;

use crate::data_root::{AGENT_PLUGINS, DataRoot, PROVIDER_PLUGINS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
    Agents,
    Providers,
}

impl Layer {
    const fn folder(self) -> &'static str {
        match self {
            Self::Agents => AGENT_PLUGINS,
            Self::Providers => PROVIDER_PLUGINS,
        }
    }
}

pub(crate) fn settle(root: &DataRoot) {
    if root.keeps_nothing() || former(&root.plugins()).is_empty() {
        return;
    }
    let agents: Vec<String> = agent_engine::plugins::declared().into_iter().map(|plugin| plugin.name).collect();
    let providers: Vec<String> =
        llm_providers::providers::all().into_iter().map(|provider| provider.id().to_owned()).collect();
    moved(&root.plugins(), &agents, &providers);
}

fn layer_of(name: &str, agents: &[String], providers: &[String]) -> Option<Layer> {
    let agent = agents.iter().any(|known| known == name);
    let provider = providers.iter().any(|known| known == name);
    match (agent, provider) {
        (true, false) => Some(Layer::Agents),
        (false, true) => Some(Layer::Providers),
        (true, true) => {
            tracing::warn!(name, "an agent plugin and a provider share a name; its old data folder stays where it is");
            None
        }
        (false, false) => None,
    }
}

fn former(plugins: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(plugins).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != AGENT_PLUGINS && name != PROVIDER_PLUGINS)
        .collect()
}

fn moved(plugins: &Path, agents: &[String], providers: &[String]) {
    for name in former(plugins) {
        let Some(layer) = layer_of(&name, agents, providers) else { continue };
        let target = plugins.join(layer.folder()).join(&name);
        let _ = std::fs::remove_dir(&target);
        if target.exists() {
            tracing::warn!(name, "a plugin's old data folder stays because its new one already exists");
            continue;
        }
        let renamed = std::fs::create_dir_all(plugins.join(layer.folder()))
            .and_then(|()| std::fs::rename(plugins.join(&name), &target));
        match renamed {
            Ok(()) => tracing::info!(name, layer = layer.folder(), "a plugin's data folder moved into its layer"),
            Err(error) => tracing::warn!(name, %error, "a plugin's old data folder could not move into its layer"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_data_folders_move_into_the_layer_that_owns_their_name_and_the_rest_stay() {
        let plugins = tempfile::tempdir().expect("plugins");
        for name in ["helper", "engine", "both", "stranger", "taken", "empty"] {
            std::fs::create_dir_all(plugins.path().join(name).join("bin")).expect("old folder");
            std::fs::write(plugins.path().join(name).join("bin").join("tool"), name).expect("file");
        }
        std::fs::create_dir_all(plugins.path().join("agents/taken/newer")).expect("already installed again");
        std::fs::create_dir_all(plugins.path().join("agents/empty")).expect("made but not used yet");
        let agents = ["helper".to_owned(), "both".to_owned(), "taken".to_owned(), "empty".to_owned()];
        let providers = ["engine".to_owned(), "both".to_owned()];

        moved(plugins.path(), &agents, &providers);
        moved(plugins.path(), &agents, &providers);

        let read = |path: &[&str]| std::fs::read_to_string(path.iter().fold(plugins.path().to_path_buf(), |at, part| at.join(part))).ok();
        assert_eq!(read(&["agents", "helper", "bin", "tool"]).as_deref(), Some("helper"));
        assert_eq!(read(&["providers", "engine", "bin", "tool"]).as_deref(), Some("engine"));
        assert_eq!(read(&["both", "bin", "tool"]).as_deref(), Some("both"), "a shared name is not guessed");
        assert_eq!(read(&["stranger", "bin", "tool"]).as_deref(), Some("stranger"), "an unknown name stays");
        assert_eq!(read(&["taken", "bin", "tool"]).as_deref(), Some("taken"), "a folder already there is not overwritten");
        assert_eq!(read(&["agents", "empty", "bin", "tool"]).as_deref(), Some("empty"), "an empty new folder gives way");
        assert!(!plugins.path().join("helper").exists() && !plugins.path().join("engine").exists());
    }
}
