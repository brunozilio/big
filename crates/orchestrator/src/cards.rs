use domain::effect::{Effect, EffectOutcome};
use domain::workflow::WorkItem;
use serde::Serialize;
use serde_json::Value;

use crate::resources::Resources;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentCard {
    pub id: String,
    pub name: String,
    pub shape: Option<String>,
    pub color: Option<String>,
}

pub fn card(resources: &Resources, name: &str) -> AgentCard {
    let text = resources.agent(name).map(|found| found.text).unwrap_or_default();
    let header = agent_engine::tools::agent_file::header(&text);
    let field = |value: &Value| value.as_str().filter(|value| !value.is_empty()).map(str::to_owned);
    AgentCard {
        id: name.to_owned(),
        name: field(&header["label"]).or_else(|| field(&header["name"])).unwrap_or_else(|| name.to_owned()),
        shape: field(&header["avatar"]["shape"]),
        color: field(&header["avatar"]["color"]),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talker {
    pub card: AgentCard,
    pub about: String,
}

pub fn talkers(resources: &Resources) -> Vec<Talker> {
    let found = resources.agents().into_iter().filter_map(|name| talker(resources, &name));
    found.collect()
}

pub fn talker(resources: &Resources, name: &str) -> Option<Talker> {
    let text = resources.agent(name)?.text;
    let header = agent_engine::tools::agent_file::header(&text);
    if header["talks"] != true && header["talks"] != "true" {
        return None;
    }
    let about = header["description"].as_str().unwrap_or_default().to_owned();
    Some(Talker { card: card(resources, name), about })
}

fn session_of(progress: &Value, outcome: Option<&EffectOutcome>) -> Option<String> {
    let done = match outcome {
        Some(EffectOutcome::Ok { value }) => value["session"].as_str(),
        _ => None,
    };
    done.or_else(|| progress["session"].as_str()).map(str::to_owned)
}

pub fn talk_sessions(item: &WorkItem) -> Vec<String> {
    let begun = item.input["session"].as_str().filter(|session| !session.is_empty()).map(str::to_owned);
    let mut found: Vec<String> = begun.into_iter().collect();
    for entry in item.effects.values() {
        let Effect::AgentRun { .. } = &entry.request.effect else { continue };
        let session = session_of(&entry.progress, entry.outcome.as_ref());
        found.extend(session.filter(|session| !found.contains(session)));
    }
    found
}

pub fn agent_by_session(items: &[WorkItem]) -> std::collections::HashMap<String, String> {
    let mut found = std::collections::HashMap::new();
    for entry in items.iter().flat_map(|item| item.effects.values()) {
        let Effect::AgentRun { agent, .. } = &entry.request.effect else { continue };
        if let Some(session) = session_of(&entry.progress, entry.outcome.as_ref()) {
            found.entry(session).or_insert_with(|| agent.clone());
        }
    }
    found
}

pub fn agents_of(items: &[WorkItem], session: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for entry in items.iter().flat_map(|item| item.effects.values()) {
        let Effect::AgentRun { agent, .. } = &entry.request.effect else { continue };
        if session_of(&entry.progress, entry.outcome.as_ref()).as_deref() == Some(session) && !names.contains(agent) {
            names.push(agent.clone());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn a_card_reads_the_label_and_the_avatar_of_the_frontmatter() {
        let text = "---\nname: dev\nlabel: Desenvolvedor\navatar:\n  shape: squircle\n  color: \"#3b82f6\"\n---\ncorpo";
        let builtin: crate::Builtin = Arc::new(move |path: &str| (path == "agents/dev.md").then(|| text.to_owned()));
        let resources = Resources::new(None, None, builtin);
        let found = card(&resources, "dev");
        assert_eq!(found.name, "Desenvolvedor");
        assert_eq!(found.shape.as_deref(), Some("squircle"));
        assert_eq!(found.color.as_deref(), Some("#3b82f6"));
        let missing = card(&resources, "x");
        assert_eq!((missing.name.as_str(), missing.shape), ("x", None));
    }
}
