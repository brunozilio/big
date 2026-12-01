use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use platform::sync::Locked;

use super::Tool;
use super::subagent_config::AgentConfig;
use crate::model::ToolSpec;

struct Link {
    tool: Box<dyn Tool>,
    next: OnceLock<Box<Link>>,
}

#[derive(Default)]
pub struct LateTools {
    allowed: AgentConfig,
    known: Mutex<HashSet<String>>,
    first: OnceLock<Box<Link>>,
}

impl std::fmt::Debug for LateTools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.specs().iter().map(|spec| &spec.name)).finish()
    }
}

impl LateTools {
    pub fn after(tools: &[Box<dyn Tool>], allowed: AgentConfig) -> Self {
        let known = tools.iter().map(|tool| tool.spec().name).collect();
        Self { allowed, known: Mutex::new(known), first: OnceLock::new() }
    }

    fn links(&self) -> impl Iterator<Item = &Link> {
        std::iter::successors(self.first.get(), |link| link.next.get()).map(Box::as_ref)
    }

    pub fn add(&self, tool: Box<dyn Tool>) {
        let name = tool.spec().name;
        let mut known = self.known.locked();
        if !self.allowed.allows(&name) || !known.insert(name) {
            return;
        }
        let end = self.links().last().map_or(&self.first, |link| &link.next);
        end.get_or_init(|| Box::new(Link { tool, next: OnceLock::new() }));
    }

    pub fn find(&self, name: &str) -> Option<&dyn Tool> {
        self.links().map(|link| link.tool.as_ref()).find(|tool| tool.spec().name == name)
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.links().map(|link| link.tool.spec()).collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::tools::{Effect, Outcome, Workspace};

    struct Named(&'static str);

    impl Tool for Named {
        fn spec(&self) -> ToolSpec {
            ToolSpec { name: self.0.into(), description: String::new(), schema: Value::Null }
        }

        fn effects(&self, _input: &Value, _workspace: &Workspace) -> Vec<Effect> {
            Vec::new()
        }

        fn summary(&self, _input: &Value) -> String {
            String::new()
        }

        fn run(&self, _input: &Value, _workspace: &Workspace) -> Outcome {
            Outcome::ok(self.0)
        }
    }

    #[test]
    fn a_late_tool_is_found_once_and_only_when_the_agent_may_use_it() {
        let config = AgentConfig { tools: Some(vec!["mcp__board__*".into()]), ..AgentConfig::default() };
        let late = LateTools::after(&[Box::new(Named("mcp__board__known"))], config);
        for name in ["mcp__board__known", "mcp__board__a", "mcp__board__a", "mcp__other__b", "mcp__board__c"] {
            late.add(Box::new(Named(name)));
        }
        let names: Vec<String> = late.specs().into_iter().map(|spec| spec.name).collect();
        assert_eq!(names, ["mcp__board__a", "mcp__board__c"]);
        assert!(late.find("mcp__board__c").is_some() && late.find("mcp__other__b").is_none());
    }
}
