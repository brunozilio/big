use content::homes::Home;

use super::Plugin;
use crate::tools::Workspace;
use crate::tools::script_tool::ScriptTool;

pub(super) fn distinct(found: Vec<Plugin>, home: &dyn Fn(&Plugin) -> Home) -> Vec<Plugin> {
    let contender = |plugin: &Plugin| found.iter().find(|other| other.name == plugin.name && home(other) != home(plugin));
    let mut kept: Vec<Plugin> = Vec::new();
    for plugin in &found {
        if let Some(other) = contender(plugin) {
            let (path, other) = (&plugin.path, &other.path);
            tracing::error!(path, other, name = plugin.name, "two folders declare a plugin of this name; both are left out");
        } else if kept.iter().any(|known| known.name == plugin.name) {
            tracing::warn!(path = plugin.path, name = plugin.name, "a plugin repeats another's name and is left out");
        } else {
            kept.push(plugin.clone());
        }
    }
    kept
}

pub(super) fn taken_over(path: &str, source: &str) -> bool {
    let Ok(loaded) = crate::tools::script_modules::given(path, source) else { return false };
    let contested = loaded.modules.iter().map(|(module, _)| module).find(|module| content::homes::contested(module));
    if let Some(module) = contested {
        tracing::error!(path, module, "two linked folders ship this file with different texts; its script owns nothing");
    }
    contested.is_some()
}

pub(crate) fn owner_of(workspace: &Workspace, tool: &ScriptTool) -> Option<String> {
    let name = tool.plugin.as_ref().filter(|_| tool.trusted)?;
    let session = workspace.services.plugins.as_ref()?;
    let plugin = session.plugins.iter().find(|plugin| plugin.name == *name)?;
    let shown = tool.shown_path();
    let path = content::homes::path_of(&tool.path).unwrap_or_else(|| shown.clone());
    let refused = if !plugin.tools.contains(&tool.spec.name) {
        Some("the plugin does not list the tool")
    } else if content::homes::of(&path) != content::homes::of(&plugin.path) {
        Some("the tool comes from another folder than the plugin")
    } else if taken_over(&shown, &tool.source) {
        Some("another folder replaces a file of the tool")
    } else {
        None
    };
    if let Some(why) = refused {
        tracing::warn!(tool = tool.spec.name, plugin = plugin.name, why, "a tool does not act for the plugin it names");
        return None;
    }
    Some(plugin.name.clone())
}
