use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Url(String),
    Command(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub path: PathBuf,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    pub target: Target,
    pub write: Option<Written>,
}

impl Opening {
    pub fn read(answer: &Value) -> Result<Self, String> {
        let url = answer["url"].as_str().map(str::trim).filter(|url| !url.is_empty());
        let command: Option<Vec<String>> = answer["command"]
            .as_array()
            .map(|words| words.iter().filter_map(Value::as_str).map(str::to_owned).collect());
        let target = match (url, command) {
            (Some(url), None) => Target::Url(url.to_owned()),
            (None, Some(words)) if words.first().is_some_and(|first| !first.trim().is_empty()) => {
                Target::Command(words)
            }
            _ => return Err("an opening answers with a url or a command list, not both".into()),
        };
        let write = match &answer["write"] {
            Value::Null => None,
            written => Some(Written {
                path: PathBuf::from(written["path"].as_str().ok_or("write needs a path")?),
                text: written["text"].as_str().ok_or("write needs a text")?.to_owned(),
            }),
        };
        Ok(Self { target, write })
    }
}

fn inside(path: &Path, within: &Path) -> bool {
    path.is_absolute()
        && path.starts_with(within)
        && path.components().all(|part| !matches!(part, Component::ParentDir | Component::CurDir))
}

pub fn prepared(opening: &Opening, within: Option<&Path>) -> std::io::Result<()> {
    let Some(written) = &opening.write else { return Ok(()) };
    let refused = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "an opening may only write beside it");
    let within = within.ok_or_else(refused)?;
    if !inside(&written.path, within) {
        return Err(refused());
    }
    if let Some(parent) = written.path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::atomic::write(&written.path, written.text.as_bytes()).map(|_| ())
}

pub fn command(target: &Target) -> Command {
    match target {
        Target::Url(url) => crate::open_url(url),
        Target::Command(words) => {
            let mut command = Command::new(&words[0]);
            command.args(&words[1..]);
            command
        }
    }
}

pub fn launch(opening: &Opening, within: Option<&Path>) -> std::io::Result<()> {
    prepared(opening, within)?;
    let mut command = command(&opening.target);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_answer_is_a_url_or_a_command_and_may_write_one_file() {
        let url = Opening::read(&json!({ "url": "scheme://x" })).expect("url");
        assert_eq!(url, Opening { target: Target::Url("scheme://x".into()), write: None });
        let run =
            Opening::read(&json!({ "command": ["tool", "--at", "/a"], "write": { "path": "/w/a", "text": "t" } }))
                .expect("command");
        assert_eq!(run.target, Target::Command(vec!["tool".into(), "--at".into(), "/a".into()]));
        assert_eq!(run.write, Some(Written { path: "/w/a".into(), text: "t".into() }));
        for wrong in
            [json!({}), json!({ "url": "a", "command": ["b"] }), json!({ "command": [] }), json!({ "url": " " })]
        {
            assert!(Opening::read(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_written_file_stays_inside_the_given_folder() {
        let dir = tempfile::tempdir().expect("dir");
        let at = |path: PathBuf| Opening {
            target: Target::Url("scheme://x".into()),
            write: Some(Written { path, text: "{}".into() }),
        };
        prepared(&at(dir.path().join("items/one.list")), Some(dir.path())).expect("written");
        assert_eq!(std::fs::read_to_string(dir.path().join("items/one.list")).expect("read"), "{}");
        assert!(prepared(&at(dir.path().join("../out.list")), Some(dir.path())).is_err());
        assert!(prepared(&at(PathBuf::from("/elsewhere/out.list")), Some(dir.path())).is_err());
        assert!(prepared(&at(dir.path().join("x")), None).is_err());
        let plain = Opening { target: Target::Url("scheme://x".into()), write: None };
        assert!(prepared(&plain, None).is_ok());
    }
}
