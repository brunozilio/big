use std::path::{Path, PathBuf};

use platform::opening::{Folder, Opening};
use serde_json::{Value, json};

pub const FOLDER: &str = "openers/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opener {
    pub path: String,
    pub name: String,
    folder: Option<PathBuf>,
}

fn named(folder: Option<&Path>, path: &str) -> Option<Opener> {
    let name = content::value_in(folder, path, "name")?;
    let name = name.as_str().map(str::trim).filter(|name| !name.is_empty())?;
    Some(Opener { path: path.to_owned(), name: name.to_owned(), folder: folder.map(Path::to_path_buf) })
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

pub fn chosen() -> Option<Opener> {
    let folder = content::folder();
    declared().iter().find_map(|path| named(folder.as_deref(), path))
}

impl Opener {
    fn asked(&self, export: &str, data: &Value) -> Result<Opening, String> {
        let answer = content::call_in(self.folder.as_deref(), &self.path, export, data)
            .ok_or_else(|| format!("{} has no {export} that answers", self.path))?;
        Opening::read(&answer).map_err(|error| format!("{}: {error}", self.path))
    }

    pub fn file(&self, file: &Path, line: u64, column: u64) -> Result<Opening, String> {
        self.asked("file", &json!({ "path": file, "line": line.max(1), "column": column.max(1) }))
    }

    pub fn folders(&self, folders: &[Folder], workspace: &Path) -> Result<Opening, String> {
        let listed: Vec<Value> =
            folders.iter().map(|folder| json!({ "name": folder.name, "path": folder.path })).collect();
        self.asked("folders", &json!({ "folders": listed, "workspace": workspace }))
    }
}

#[cfg(test)]
mod tests {
    use platform::opening::Target;

    use super::*;

    const OPENER: &str = r#"
export const name = "Viewer";
export function file({ path, line, column }) {
  return { url: `viewer://open${path}?at=${line},${column}` };
}
export function folders({ folders, workspace }) {
  if (folders.length === 1) return { command: ["viewer", folders[0].path] };
  const file = `${workspace}.list`;
  return { command: ["viewer", file], write: { path: file, text: folders.map((one) => one.name).join(",") } };
}
"#;

    fn opener(dir: &Path) -> Opener {
        let path = "openers/test-viewer.ts";
        std::fs::create_dir_all(dir.join(FOLDER)).expect("dir");
        std::fs::write(dir.join(path), OPENER).expect("opener");
        named(Some(dir), path).expect("named")
    }

    #[test]
    fn a_declared_opener_answers_a_file_with_its_position() {
        let dir = tempfile::tempdir().expect("dir");
        let opener = opener(dir.path());
        assert_eq!(opener.name, "Viewer");
        let opening = opener.file(Path::new("/w/a.rs"), 9, 0).expect("file");
        assert_eq!(opening.target, Target::Url("viewer://open/w/a.rs?at=9,1".into()));
    }

    #[test]
    fn several_folders_may_ask_for_one_file_beside_the_workspace() {
        let dir = tempfile::tempdir().expect("dir");
        let opener = opener(dir.path());
        let one = [Folder { name: "api".into(), path: "/w/api".into() }];
        let both = [one[0].clone(), Folder { name: "web".into(), path: "/w/web".into() }];
        let single = opener.folders(&one, Path::new("/d/item")).expect("one");
        assert_eq!(single.target, Target::Command(vec!["viewer".into(), "/w/api".into()]));
        assert_eq!(single.write, None);
        let many = opener.folders(&both, Path::new("/d/item")).expect("many");
        let written = many.write.expect("written");
        assert_eq!((written.path, written.text), ("/d/item.list".into(), "api,web".to_owned()));
    }

    #[test]
    fn a_file_without_a_name_is_no_opener() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::create_dir_all(dir.path().join(FOLDER)).expect("dir");
        std::fs::write(dir.path().join("openers/nameless.ts"), "export function file() { return {}; }").expect("w");
        assert!(named(Some(dir.path()), "openers/nameless.ts").is_none());
        assert!(declared().iter().all(|path| path.starts_with(FOLDER)));
    }
}
