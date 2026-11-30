use super::agent_file;
use super::subagent::FoundAgent;
use crate::transcript::{Block, Message, Role};

pub const FORK: &str = "fork";

pub fn fork_preamble() -> String {
    content::render("agents/fork.ts", &content::with_brand(&serde_json::Value::Null)).trim().to_owned()
}

pub fn general() -> String {
    content::render("agents/general-purpose.ts", &content::with_brand(&serde_json::Value::Null)).trim().to_owned()
}

pub fn is_fork(input: &serde_json::Value) -> bool {
    input["subagent_type"].as_str() == Some(FORK)
}

pub fn fork_history(parent: &[Message], directive: &str) -> Vec<Message> {
    let mut history = parent.to_vec();
    let mut blocks: Vec<Block> = parent
        .last()
        .filter(|message| message.role == Role::Assistant)
        .map(|message| {
            message
                .tool_uses()
                .map(|(id, _, _)| Block::ToolResult {
                    id: id.to_owned(),
                    content: "Fork started: it runs apart and reports back.".into(),
                    is_error: false,
                })
                .collect()
        })
        .unwrap_or_default();
    blocks.push(Block::Text(format!("{}\n{directive}", fork_preamble())));
    history.push(Message { role: Role::User, blocks });
    history
}

fn loaded(path: &str) -> Option<FoundAgent> {
    let source = content::source(path)?;
    let text = agent_file::markdown(path, &source, &crate::hooks::runs_from(path))
        .inspect_err(|error| tracing::error!(%error, path, "a built-in agent does not load"))
        .ok()?;
    Some(super::subagent::parsed(agent_file::stem(path), &text, None, true))
}

pub fn all() -> Vec<FoundAgent> {
    content::builtin_files("agents/")
        .into_iter()
        .filter(|(path, _)| agent_file::EXTENSIONS.iter().any(|ext| path.ends_with(&format!(".{ext}"))))
        .filter_map(|(path, _)| loaded(path))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use domain::PermissionMode;

    const SEARCHER: &str = r##"export const spec = { name: "Searcher", description: "Searches.", disallowedTools: ["Agent", "Edit", "Write"], omitInstructions: true };
export default `Reads only.`;
"##;

    const PLANNER: &str = r##"export const spec = {
  name: "planner", label: "Planner", description: "Plans in {{DIR}}.", tools: ["Read", "mcp__*"], permissionMode: "plan",
  observer: ["watcher"], skills: ["outline"], avatar: { shape: "drop", color: "#f59e0b" },
};
export default `You are the {{NAME}} planner.`;
"##;

    fn fixture(source: &str) -> FoundAgent {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(folder.path().join("agents")).expect("dir");
        std::fs::write(folder.path().join("agents/fixture.ts"), source).expect("write");
        assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()));
        loaded("agents/fixture.ts").expect("loads")
    }

    #[test]
    fn an_agent_that_may_not_write_is_not_given_the_tools_that_do() {
        let agent = fixture(SEARCHER);
        assert_eq!(agent.config.error, None);
        assert!(agent.config.allows("Read") && agent.config.allows("Bash"));
        assert!(!agent.config.allows("Edit") && !agent.config.allows("Write") && !agent.config.allows("Agent"));
        assert!(agent.config.omit_instructions);
    }

    #[test]
    fn a_fork_keeps_the_parents_tools_and_no_text_leaves_a_mark_unfilled() {
        let fork = all().into_iter().find(|agent| agent.name == FORK).expect("built in");
        assert!(fork.config.allows("Edit"));
        for agent in all() {
            assert!(!agent.instructions.contains("{READ_ONLY}"), "{}", agent.name);
        }
    }

    #[test]
    fn general_tasks_use_the_shipped_agent_definition() {
        let agents = all();
        let agent = agents.iter().find(|agent| agent.name == "general-purpose").expect("general agent");
        assert_eq!(agent.instructions, general());
        assert!(agent.config.error.is_none());
        let chosen = super::super::subagent::chosen(&agents, &serde_json::json!({})).expect("default");
        assert_eq!(chosen.map(|agent| agent.name.as_str()), Some("general-purpose"));
    }

    #[test]
    fn an_agent_s_file_declares_its_mode_skills_observers_and_avatar() {
        let agent = fixture(PLANNER);
        assert_eq!(agent.config.error, None);
        assert_eq!(agent.config.label.as_deref(), Some("Planner"));
        let avatar = agent.config.avatar.as_ref().expect("avatar");
        assert_eq!((avatar.shape.as_str(), avatar.color.as_str()), ("drop", "#f59e0b"));
        assert_eq!(agent.config.permission, Some(PermissionMode::Plan));
        assert_eq!(agent.config.model, None, "the model is left on auto");
        assert_eq!(agent.config.observers, ["watcher"]);
        assert_eq!(agent.config.skills, ["outline"]);
        assert!(agent.instructions.contains(brand::NAME) && !agent.instructions.contains("{{"));
        assert!(!agent.config.allows("Edit") && agent.config.allows("mcp__any__tool"));
    }

    #[test]
    fn a_fork_answers_the_parents_calls_and_then_reads_its_directive() {
        let call = |id: &str| Block::ToolUse {
            id: id.into(),
            name: "Agent".into(),
            input: serde_json::json!({"subagent_type": "fork", "prompt": "x"}),
        };
        let parent = vec![Message::user("Ship it"), Message::assistant(vec![call("a"), call("b")])];
        let history = fork_history(&parent, "Check the tests");
        assert_eq!(history.len(), 3);
        assert_eq!(&history[..2], &parent[..]);
        let answers: Vec<&str> = history[2]
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::ToolResult { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(answers, ["a", "b"]);
        assert!(history[2].text().ends_with("Your directive:\nCheck the tests"));
        assert!(is_fork(&serde_json::json!({"subagent_type": "fork"})));
        assert!(!is_fork(&serde_json::json!({"subagent_type": "Explore"})));
    }

    #[test]
    fn every_built_in_agent_loads() {
        for agent in all() {
            assert_eq!(agent.config.error, None, "{}", agent.name);
        }
    }
}
