use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::Value;

use super::shells::{self, Watch};
use crate::tools::Workspace;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Follow {
    pub command: String,
    pub folder: PathBuf,
    pub env: Vec<(String, String)>,
}

impl Follow {
    pub fn read(value: &Value, project: &Path) -> Result<Self, String> {
        let command = value["command"].as_str().map(str::trim).filter(|command| !command.is_empty());
        let command = command.ok_or("run.command must be a text")?.to_owned();
        let folder = match &value["folder"] {
            Value::Null => project.to_path_buf(),
            Value::String(folder) => project.join(folder),
            _ => return Err("run.folder must be a path".into()),
        };
        let up = folder.components().any(|part| part == std::path::Component::ParentDir);
        if up || !folder.starts_with(project) {
            return Err(format!("run.folder {} is outside the project", folder.display()));
        }
        let env = value["env"].as_object().into_iter().flatten();
        let env = env.filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned()))).collect();
        Ok(Self { command, folder, env })
    }

    fn label(&self, project: &Path) -> String {
        match self.folder.strip_prefix(project) {
            Ok(inner) if !inner.as_os_str().is_empty() => format!("{} in {}", self.command, inner.display()),
            _ => self.command.clone(),
        }
    }
}

pub fn start(workspace: &Workspace, run: &Follow) -> String {
    let client = workspace.credentials.client;
    let label = run.label(&workspace.cwd);
    let stale = shells::list(client).into_iter().filter(|(_, command, _)| *command == label);
    for (id, _, _) in stale.collect::<Vec<_>>() {
        shells::kill(client, &id);
        crate::tools::inbox::withdraw(client, &shells::ended_source(&id));
    }
    let started = workspace.launched(platform::shell(&run.command)).and_then(|mut shell| {
        shell.current_dir(&run.folder).envs(run.env.iter().cloned()).stdin(Stdio::null());
        shells::start(workspace, &label, &mut shell)
    });
    match started {
        Ok(id) => {
            shells::watch(id.clone(), client, Watch::End);
            format!("Started {label} as {id} for this change; its result will reach you when it ends.")
        }
        Err(error) => {
            tracing::warn!(%error, "what a plugin runs after a change did not start");
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_run_stays_in_the_project_and_its_label_names_the_folder() {
        let project = Path::new("/repo");
        let run = |value| Follow::read(&value, project);
        let store = run(json!({ "command": "check .", "folder": "/repo/pkg/store", "env": { "A": "1", "B": 2 } }));
        let store = store.expect("store");
        assert_eq!(store.label(project), "check . in pkg/store");
        assert_eq!(store.env, [("A".to_owned(), "1".to_owned())]);
        assert_eq!(run(json!({ "command": "check .", "folder": "pkg/store" })).expect("relative").folder, store.folder);
        assert_eq!(run(json!({ "command": "check ." })).expect("root").label(project), "check .");
        for wrong in [
            json!({ "command": " " }),
            json!({ "command": "x", "folder": "/etc" }),
            json!({ "command": "x", "folder": "../other" }),
            json!({ "command": "x", "folder": "/repo/../etc" }),
            json!({ "command": "x", "folder": 3 }),
            json!("x"),
        ] {
            assert!(run(wrong.clone()).is_err(), "{wrong}");
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod running {
    use super::*;

    fn of(client: u64, folders: &[&str]) -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().expect("dir");
        for folder in folders {
            std::fs::create_dir(dir.path().join(folder)).expect("folder");
        }
        let mut workspace = Workspace::new(dir.path());
        workspace.credentials.client = client;
        (dir, workspace)
    }

    fn run(workspace: &Workspace, command: &str, folder: &str) -> String {
        let run = Follow { command: command.into(), folder: workspace.cwd.join(folder), env: Vec::new() };
        start(workspace, &run)
    }

    fn id(text: &str) -> String {
        let id = text.split(" as ").nth(1).and_then(|rest| rest.split(' ').next());
        id.unwrap_or_else(|| panic!("no id in {text}")).to_owned()
    }

    #[test]
    fn a_newer_run_replaces_its_own_folder_s_and_others_go_on_beside_it() {
        let (_dir, workspace) = of(9_352, &["store", "api"]);
        let first = run(&workspace, "sleep 30", "store");
        let again = run(&workspace, "sleep 30", "store");
        let api = run(&workspace, "sleep 30", "api");
        assert!(again.starts_with("Started sleep 30 in store as bash_"), "{again}");
        assert!(api.starts_with("Started sleep 30 in api as bash_"), "{api}");
        let mut listed: Vec<String> = shells::list(9_352).into_iter().map(|(id, _, _)| id).collect();
        let mut expected = vec![id(&again), id(&api)];
        listed.sort();
        expected.sort();
        assert_eq!(listed, expected, "the replaced run {first} is gone");
        shells::kill_client(9_352);
    }

    #[test]
    fn its_variables_are_set_and_its_end_reaches_the_agent() {
        let (_dir, workspace) = of(9_354, &[]);
        let env = vec![("MARK".to_owned(), "set".to_owned())];
        let run = Follow { command: "echo $MARK".into(), folder: workspace.cwd.clone(), env };
        let id = id(&start(&workspace, &run));
        let notices = ended(9_354);
        assert!(notices[0].text.contains("`echo $MARK` finished (exit code 0)"), "{notices:?}");
        assert_eq!(shells::read(9_354, &id).expect("read").text, "set\n");
    }

    fn ended(client: u64) -> Vec<domain::inbox::Notice> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            let notices = crate::tools::inbox::take(client);
            if !notices.is_empty() {
                return notices;
            }
            assert!(std::time::Instant::now() < deadline, "the run never ended");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[test]
    fn a_finished_result_not_yet_delivered_is_withdrawn_when_a_newer_run_comes() {
        let (_dir, workspace) = of(9_353, &["store"]);
        let first = id(&run(&workspace, "echo done", "store"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while !shells::told_of_end(&first) {
            assert!(std::time::Instant::now() < deadline, "the first run never ended");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        run(&workspace, "echo done", "store");
        let notices = crate::tools::inbox::take(9_353);
        let stale = shells::ended_source(&first);
        assert!(notices.iter().all(|notice| notice.source != stale), "{notices:?}");
        shells::kill_client(9_353);
        crate::tools::inbox::forget_client(9_353);
    }
}
