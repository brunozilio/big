use std::path::Path;

use domain::computer::Computer;
use domain::operation::Profile;
use serde_json::Value;

use super::script_tool::ScriptTool;
use super::traits::Away;
use super::{Effect, Outcome, Tool, Workspace};
use crate::model::ToolSpec;

struct There {
    tool: Box<dyn Tool>,
    computer: Computer,
}

fn moved(value: &Value, folder: &str, to: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(folder, to)),
        Value::Array(all) => Value::Array(all.iter().map(|one| moved(one, folder, to)).collect()),
        Value::Object(fields) => {
            Value::Object(fields.iter().map(|(name, one)| (name.clone(), moved(one, folder, to))).collect())
        }
        other => other.clone(),
    }
}

impl There {
    fn script(&self) -> Option<&ScriptTool> {
        self.tool.script()
    }

    fn seen_from(&self, input: &Value, cwd: &Path) -> Value {
        moved(input, self.computer.0.folder(), &cwd.display().to_string())
    }
}

impl Tool for There {
    fn spec(&self) -> ToolSpec {
        self.tool.spec()
    }

    fn effects(&self, input: &Value, workspace: &Workspace) -> Vec<Effect> {
        self.tool.effects(&self.seen_from(input, &workspace.cwd), workspace)
    }

    fn summary(&self, input: &Value) -> String {
        self.tool.summary(input)
    }

    fn run(&self, input: &Value, workspace: &Workspace) -> Outcome {
        let answer = self.computer.0.run(&self.tool.spec().name, input, &workspace.stop.flag());
        serde_json::from_value(answer).unwrap_or_else(|error| Outcome::error(format!("the computer answered badly: {error}")))
    }

    fn offered(&self, workspace: &Workspace) -> bool {
        self.tool.offered(workspace)
    }

    fn serial(&self) -> bool {
        self.tool.serial()
    }

    fn deferrable(&self) -> bool {
        self.tool.deferrable()
    }

    fn top_level_only(&self) -> bool {
        self.script().is_some_and(|script| script.top_level_only)
    }

    fn clearable(&self) -> bool {
        self.script().is_some_and(|script| script.clearable)
    }

    fn profile(&self) -> Option<Profile> {
        self.tool.profile()
    }
}

pub fn place(tools: Vec<Box<dyn Tool>>, computer: &Computer) -> Vec<Box<dyn Tool>> {
    let placed = |tool: Box<dyn Tool>| -> Option<Box<dyn Tool>> {
        match super::traits::of(tool.as_ref()).and_then(|traits| traits.away) {
            None => Some(tool),
            Some(Away::Off) => None,
            Some(Away::There) => Some(Box::new(There { tool, computer: computer.clone() })),
        }
    };
    tools.into_iter().filter_map(placed).collect()
}

pub fn runs_there() -> Vec<Box<dyn Tool>> {
    let there = |tool: &dyn Tool| super::traits::of(tool).is_some_and(|traits| traits.away == Some(Away::There));
    super::standard().into_iter().filter(|tool| there(tool.as_ref())).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    use domain::computer::Elsewhere;
    use serde_json::json;

    use super::*;

    #[derive(Default)]
    struct Far {
        asked: Mutex<Vec<(String, Value)>>,
    }

    impl Elsewhere for Far {
        fn folder(&self) -> &str {
            "/home/ana/rocket"
        }

        fn run(&self, tool: &str, input: &Value, _stop: &AtomicBool) -> Value {
            self.asked.lock().expect("asked").push((tool.to_owned(), input.clone()));
            serde_json::to_value(Outcome::ok("from there")).expect("json")
        }
    }

    fn placed() -> (Arc<Far>, Vec<Box<dyn Tool>>) {
        let far = Arc::new(Far::default());
        let computer = Computer(Arc::clone(&far) as Arc<dyn Elsewhere>);
        (far, place(crate::tools::standard(), &computer))
    }

    #[test]
    fn the_tools_of_the_folder_run_on_the_computer_that_holds_it() {
        let (far, tools) = placed();
        let read = tools.iter().find(|tool| tool.spec().name == "Read").expect("Read");
        let outcome = read.run(&json!({ "file_path": "/home/ana/rocket/a.txt" }), &Workspace::new("/scratch"));
        assert_eq!(outcome.content, "from there");
        let asked = far.asked.lock().expect("asked").clone();
        assert_eq!(asked, [("Read".to_owned(), json!({ "file_path": "/home/ana/rocket/a.txt" }))]);
        for name in ["Write", "Edit", "Glob", "Grep", "Bash", "BashOutput", "KillShell"] {
            let tool = tools.iter().find(|tool| tool.spec().name == name).unwrap_or_else(|| panic!("{name}"));
            assert!(tool.script().is_none(), "{name} never runs on the server");
        }
    }

    #[test]
    fn what_touches_the_server_s_own_folder_is_left_out_and_the_rest_stays() {
        let (_, tools) = placed();
        let has = |name: &str| tools.iter().any(|tool| tool.spec().name == name);
        assert!(!has("REPL") && !has("Monitor") && !has("Watch") && !has("Artifact"));
        assert!(has("WebFetch") && has("AskUserQuestion"));
    }

    #[test]
    fn a_path_of_the_computer_is_judged_as_the_conversation_s_folder() {
        let (_, tools) = placed();
        let write = tools.iter().find(|tool| tool.spec().name == "Write").expect("Write");
        let scratch = tempfile::tempdir().expect("scratch");
        let workspace = Workspace::new(scratch.path());
        let guards = |path: &str| {
            let effects = write.effects(&json!({ "file_path": path, "content": "x" }), &workspace);
            let bounds = workspace.bounds();
            effects.iter().any(|effect| match effect {
                Effect::WritePath(place) => bounds.guard(&place.real).is_some(),
                _ => false,
            })
        };
        assert!(!guards("/home/ana/rocket/src/a.rs"));
        assert!(!guards("src/a.rs"));
        assert!(guards("/home/ana/.ssh/config"));
        assert!(guards("/home/ana/rocket/.git/hooks/x"));
    }
}
