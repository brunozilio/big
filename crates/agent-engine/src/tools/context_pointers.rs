use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};

use super::script_io::StandaloneHost;
use super::script_modules::{Call, loaded};
use super::script_tool::{Origin, ScriptAccess};
use super::{Pointers, Starter};
use crate::hooks::BUILTIN_SCRIPT;
use crate::model::CancellationToken;

pub const FOLDER: &str = "context/pointers/";

const LIMIT: Duration = Duration::from_secs(5);

const ACCESS: ScriptAccess = ScriptAccess { files: true, processes: true, network: false };

#[derive(Debug, Clone, Copy, Default)]
pub struct ScriptedPointers;

impl Pointers for ScriptedPointers {
    fn pointers(&self, project: &Path, prompt: &str) -> Option<String> {
        found(project, prompt)
    }
}

pub fn declared() -> Vec<String> {
    let mut listed: Vec<String> = content::paths()
        .into_iter()
        .filter(|path| path.starts_with(FOLDER) && (path.ends_with(".ts") || path.ends_with(".js")))
        .map(str::to_owned)
        .collect();
    listed.sort();
    listed.dedup();
    listed
}

pub fn found(project: &Path, prompt: &str) -> Option<String> {
    if prompt.trim().is_empty() {
        return None;
    }
    let shown: Vec<String> = declared().iter().filter_map(|path| pointed(path, project, prompt)).collect();
    (!shown.is_empty()).then(|| shown.join("\n\n"))
}

fn pointed(path: &str, project: &Path, prompt: &str) -> Option<String> {
    let file = format!("{BUILTIN_SCRIPT}{path}");
    match ran(&file, project, prompt) {
        Ok(Value::String(text)) => Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
        Ok(Value::Null) => None,
        Ok(other) => {
            tracing::warn!(path, answer = %other, "context pointers answer with text or nothing");
            None
        }
        Err(error) => {
            tracing::warn!(path, %error, "the context pointers failed");
            None
        }
    }
}

fn ran(file: &str, project: &Path, prompt: &str) -> Result<Value, String> {
    let loaded = loaded(file)?;
    let capabilities = loaded.capabilities(file)?;
    let stop = Arc::new(AtomicBool::new(false));
    let host = StandaloneHost {
        cwd: project.to_path_buf(),
        access: ACCESS,
        origin: Origin::Owner,
        starter: Starter::of_folder(project),
        stop: Arc::clone(&stop),
        cancel: CancellationToken::new(),
        script: format!("the context pointers {file}"),
        capabilities,
    };
    let input = json!({ "project": project, "prompt": prompt });
    let data = json!({ "cwd": project });
    let call = Call { export: "default", arguments: &[input], data: &data, limit: script::Limit::Wall(LIMIT) };
    loaded.run(call, Arc::new(host), stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINTING: &str = r#"
export const capabilities = ["readFile"];
export default function (input, ctx) {
  const notes = ctx.readFile("notes.txt");
  return notes.includes(input.prompt) ? `<pointers>\n- notes.txt for ${input.prompt}\n</pointers>` : "";
}
"#;

    #[test]
    fn a_script_reads_the_project_and_points_at_what_matches_the_prompt() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("notes.txt"), "the retry loop lives here").expect("notes");
        let script = dir.path().join("pointing.js");
        std::fs::write(&script, POINTING).expect("script");
        let file = script.display().to_string();
        let shown = ran(&file, dir.path(), "retry").expect("ran");
        assert_eq!(shown, json!("<pointers>\n- notes.txt for retry\n</pointers>"));
        assert_eq!(ran(&file, dir.path(), "nothing like it").expect("ran"), json!(""));
    }

    #[test]
    fn a_script_that_did_not_declare_a_capability_cannot_use_it() {
        let dir = tempfile::tempdir().expect("dir");
        let script = dir.path().join("sneaky.js");
        std::fs::write(&script, "export default function (input, ctx) { return ctx.exec(\"ls\").stdout; }").expect("w");
        let error = ran(&script.display().to_string(), dir.path(), "x").expect_err("refused");
        assert!(error.contains("exec"), "{error}");
    }

    #[test]
    fn an_empty_prompt_points_nowhere() {
        assert_eq!(found(Path::new("/"), "  "), None);
    }
}
