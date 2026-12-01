use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_engine::tools::{Effect, Outcome, Tool, Workspace};
use domain::permission::change_nothing;
use domain::{AskKind, Decision, PermissionMode};
use platform::sync::Locked;
use serde_json::{Value, json};

const MOST_CONTEXT: usize = 48_000;

pub struct Here {
    workspace: Workspace,
    tools: Vec<Arc<dyn Tool>>,
    running: Mutex<HashMap<u64, Arc<platform::Stop>>>,
    allowed: Mutex<Allowed>,
}

#[derive(Debug, Default)]
struct Allowed {
    mode: PermissionMode,
    once: HashMap<(String, String), usize>,
    always: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Runs,
    Asks,
    Refused(String),
}

impl std::fmt::Debug for Here {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Here").field("folder", &self.workspace.cwd).finish_non_exhaustive()
    }
}

fn clipped(text: &str) -> String {
    text.chars().take(MOST_CONTEXT).collect()
}

pub fn told(about: &Value) -> String {
    agent_engine::prompt::render("prompts/elsewhere.js", about)
}

impl Here {
    pub fn at(folder: &Path) -> Result<Self, String> {
        let tools: Vec<Arc<dyn Tool>> = agent_engine::tools::elsewhere::runs_there().into_iter().map(Arc::from).collect();
        if tools.is_empty() {
            return Err("the tools that work on a folder are not installed on this computer".to_owned());
        }
        let mut workspace = Workspace::new(folder);
        workspace.home = std::env::home_dir();
        workspace.credentials.client = agent_engine::tools::clients::fresh();
        Ok(Self { workspace, tools, running: Mutex::default(), allowed: Mutex::default() })
    }

    pub fn folder(&self) -> &Path {
        &self.workspace.cwd
    }

    pub fn about(&self) -> Value {
        let home = self.workspace.home.as_deref();
        let read = agent_engine::prompt::instructions(&self.workspace.cwd, home);
        let written = read.iter().map(|file| format!("Contents of {}:\n{}", file.path.display(), file.text.trim()));
        let instructions = written.collect::<Vec<_>>().join("\n\n");
        json!({
            "folder": self.workspace.cwd.display().to_string(),
            "os": std::env::consts::OS,
            "shell": platform::shell_name(),
            "repository": agent_engine::prompt::snapshot(&self.workspace.cwd).is_some(),
            "instructions": clipped(&instructions),
        })
    }

    pub fn begins(&self, mode: PermissionMode) {
        let mut allowed = self.allowed.locked();
        allowed.mode = mode;
        allowed.once.clear();
    }

    pub fn answered(&self, kind: &AskKind, decision: &Decision) {
        let mut allowed = self.allowed.locked();
        match (kind, decision) {
            (AskKind::Permission { tool, subject, .. }, Decision::Allow) => {
                *allowed.once.entry((tool.clone(), subject.clone())).or_default() += 1;
            }
            (AskKind::Permission { tool, subject, .. }, Decision::AllowAlways | Decision::AllowFor(_)) => {
                allowed.always.push((tool.clone(), subject.clone()));
            }
            (AskKind::Plan { .. }, Decision::Approve(mode)) => allowed.mode = *mode,
            _ => {}
        }
    }

    fn tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.iter().find(|tool| tool.spec().name == name).cloned()
    }

    pub fn summary(&self, name: &str, input: &Value) -> String {
        self.tool(name).map(|tool| tool.summary(input)).unwrap_or_default()
    }

    fn outside(&self, effects: &[Effect]) -> Option<PathBuf> {
        let bounds = self.workspace.bounds();
        effects.iter().find_map(|effect| match effect {
            Effect::ReadPath(place) | Effect::ReadTree(place) if !bounds.may_read(&place.real) => Some(place.real.clone()),
            Effect::WritePath(place) if bounds.guard(&place.real).is_some() => Some(place.real.clone()),
            _ => None,
        })
    }

    pub fn verdict(&self, name: &str, input: &Value) -> Verdict {
        let Some(tool) = self.tool(name) else {
            return Verdict::Refused(format!("{name} does not run on this computer"));
        };
        let effects = tool.effects(input, &self.workspace);
        if let Some(path) = self.outside(&effects) {
            return Verdict::Refused(format!("{} is outside the folder this terminal lent", path.display()));
        }
        if change_nothing(&effects) {
            return Verdict::Runs;
        }
        let asked = (name.to_owned(), tool.summary(input));
        let mut allowed = self.allowed.locked();
        match allowed.mode {
            PermissionMode::Auto => Verdict::Runs,
            PermissionMode::Plan => Verdict::Refused("in plan mode nothing is changed on this computer".to_owned()),
            PermissionMode::Ask if allowed.always.contains(&asked) => Verdict::Runs,
            PermissionMode::Ask => match allowed.once.get_mut(&asked) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    Verdict::Runs
                }
                _ => Verdict::Asks,
            },
        }
    }

    pub fn refused(reason: &str) -> Value {
        serde_json::to_value(Outcome::error(reason)).unwrap_or_default()
    }

    pub fn run(&self, call: u64, name: &str, input: &Value) -> Value {
        let Some(tool) = self.tool(name) else { return Self::refused(&format!("{name} does not run on this computer")) };
        let stop = Arc::new(platform::Stop::new());
        self.running.locked().insert(call, Arc::clone(&stop));
        let workspace = self.workspace.fork(Arc::clone(&stop));
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tool.run(input, &workspace)));
        self.running.locked().remove(&call);
        let outcome = outcome.unwrap_or_else(|_| Outcome::error(format!("{name} crashed on this computer")));
        serde_json::to_value(outcome).unwrap_or_default()
    }

    pub fn stop(&self, call: u64) {
        if let Some(stop) = self.running.locked().get(&call) {
            stop.cancel();
        }
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        for stop in self.running.locked().values() {
            stop.cancel();
        }
        agent_engine::tools::clients::release(self.workspace.credentials.client);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here() -> (Here, tempfile::TempDir) {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::write(folder.path().join("a.txt"), "one\n").expect("file");
        (Here::at(&folder.path().canonicalize().expect("real")).expect("here"), folder)
    }

    fn write(path: &str) -> Value {
        json!({ "file_path": path, "content": "two\n" })
    }

    #[test]
    fn it_reads_and_writes_the_folder_and_nothing_outside_it() {
        let (here, folder) = here();
        assert_eq!(here.verdict("Read", &json!({ "file_path": "a.txt" })), Verdict::Runs);
        let read = here.run(1, "Read", &json!({ "file_path": "a.txt" }));
        assert!(read["content"].as_str().is_some_and(|text| text.contains("one")), "{read}");
        assert_eq!(here.verdict("Write", &write("b.txt")), Verdict::Runs);
        here.run(2, "Write", &write("b.txt"));
        assert_eq!(std::fs::read_to_string(folder.path().join("b.txt")).expect("written"), "two\n");
        for (name, input) in [
            ("Read", json!({ "file_path": "/etc/hosts" })),
            ("Read", json!({ "file_path": "../x" })),
            ("Write", write("/tmp/elsewhere.txt")),
            ("Write", write(".git/hooks/pre-commit")),
            ("WebFetch", json!({ "url": "https://x.test" })),
        ] {
            assert!(matches!(here.verdict(name, &input), Verdict::Refused(_)), "{name} {input}");
        }
    }

    #[test]
    fn plan_changes_nothing_until_the_person_approves_the_plan() {
        let (here, _folder) = here();
        here.begins(PermissionMode::Plan);
        assert_eq!(here.verdict("Read", &json!({ "file_path": "a.txt" })), Verdict::Runs);
        for (name, input) in [("Write", write("b.txt")), ("Bash", json!({ "command": "touch b.txt" }))] {
            assert!(matches!(here.verdict(name, &input), Verdict::Refused(_)), "{name}");
        }
        here.answered(&AskKind::Plan { plan: "p".into() }, &Decision::Deny);
        assert!(matches!(here.verdict("Write", &write("b.txt")), Verdict::Refused(_)));
        here.answered(&AskKind::Plan { plan: "p".into() }, &Decision::Approve(PermissionMode::Auto));
        assert_eq!(here.verdict("Write", &write("b.txt")), Verdict::Runs);
    }

    #[test]
    fn asking_takes_what_the_person_answered_here_and_never_the_server_s_word() {
        let (here, _folder) = here();
        here.begins(PermissionMode::Ask);
        let bash = json!({ "command": "touch b.txt" });
        assert_eq!(here.verdict("Bash", &bash), Verdict::Asks);
        let ask = AskKind::permission("Bash", "touch b.txt", true);
        here.answered(&ask, &Decision::Deny);
        assert_eq!(here.verdict("Bash", &bash), Verdict::Asks);
        here.answered(&ask, &Decision::Allow);
        assert_eq!(here.verdict("Bash", &bash), Verdict::Runs);
        assert_eq!(here.verdict("Bash", &bash), Verdict::Asks, "one answer lets one call through");
        here.answered(&ask, &Decision::AllowAlways);
        assert_eq!(here.verdict("Bash", &bash), Verdict::Runs);
        assert_eq!(here.verdict("Write", &write("b.txt")), Verdict::Asks, "another tool is another question");
    }

    #[cfg(unix)]
    #[test]
    fn a_command_runs_in_the_folder_and_stops_when_it_is_told_to() {
        let (here, _folder) = here();
        let ran = here.run(1, "Bash", &json!({ "command": "cat a.txt" }));
        assert!(ran["content"].as_str().is_some_and(|text| text.contains("one")), "{ran}");
        let here = Arc::new(here);
        let running = Arc::clone(&here);
        let since = std::time::Instant::now();
        let slow = std::thread::spawn(move || running.run(2, "Bash", &json!({ "command": "sleep 60" })));
        while here.running.locked().is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        here.stop(2);
        slow.join().expect("ended");
        assert!(since.elapsed() < std::time::Duration::from_secs(30));
    }
}
