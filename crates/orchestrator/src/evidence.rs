use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

const SOURCES: (&str, &str) = ("project-evidence.ts", "SOURCES");
const FILE_LIMIT: usize = 3000;
const READ_LIMIT: u64 = 1_000_000;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Source {
    pub label: String,
    pub path: String,
    pub field: String,
    pub lines: String,
    pub variables: bool,
}

impl Source {
    fn whole(&self, folder: &Path) -> Option<String> {
        let place = content::override_path(folder, &self.path).filter(|_| !self.path.is_empty())?;
        if place.is_dir() { every(folder, &place) } else { file(folder, &place) }
    }

    fn text(&self, folder: &Path) -> Option<String> {
        let whole = self.whole(folder)?;
        let picked = if self.field.is_empty() { whole } else { self.field_of(&whole)? };
        let kept = if self.lines.is_empty() { picked } else { self.lines_of(&picked) };
        Some(kept).filter(|text| !text.trim().is_empty())
    }

    fn field_of(&self, text: &str) -> Option<String> {
        let found = serde_json::from_str::<Value>(text).ok()?.get(&self.field)?.clone();
        (!found.is_null()).then(|| found.to_string())
    }

    fn lines_of(&self, text: &str) -> String {
        let starting = |line: &&str| line.starts_with(&self.lines);
        text.lines().map(str::trim).filter(starting).collect::<Vec<_>>().join("\n")
    }
}

fn file(folder: &Path, place: &Path) -> Option<String> {
    let root = std::fs::canonicalize(folder).ok()?;
    let real = std::fs::canonicalize(place).ok().filter(|real| real.starts_with(&root))?;
    let known = std::fs::metadata(&real).ok()?;
    if !known.is_file() || known.len() > READ_LIMIT {
        return None;
    }
    std::fs::read_to_string(real).ok().filter(|text| !text.trim().is_empty())
}

fn every(folder: &Path, place: &Path) -> Option<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(place).ok()?.flatten().map(|entry| entry.path()).collect();
    files.sort();
    let texts: Vec<String> = files.iter().filter_map(|found| file(folder, found)).collect();
    Some(texts.join("\n"))
}

fn clipped(text: &str) -> String {
    text.chars().take(FILE_LIMIT).collect()
}

pub fn sources() -> Vec<Source> {
    let found = content::value(SOURCES.0, SOURCES.1).unwrap_or_default();
    let listed = found.as_array().map(Vec::as_slice).unwrap_or_default();
    listed.iter().filter_map(|source| serde_json::from_value(source.clone()).ok()).collect()
}

pub fn project(folder: &Path, sources: &[Source]) -> String {
    let notes = std::iter::once(brand::INSTRUCTIONS).chain(brand::agent::PROJECT_NOTES.split_whitespace());
    let found: Vec<String> = sources
        .iter()
        .filter(|source| !source.variables)
        .map(|source| (source.label.as_str(), source.text(folder)))
        .chain(notes.map(|name| (name, file(folder, &folder.join(name)))))
        .filter_map(|(label, text)| text.map(|text| format!("### {label}\n{}", clipped(&text))))
        .collect();
    if found.is_empty() { String::new() } else { format!("## Project {}\n{}", folder.display(), found.join("\n\n")) }
}

fn variable(line: &str) -> Option<String> {
    let line = line.trim().strip_prefix("export ").unwrap_or(line.trim());
    let name = line.split_once('=')?.0.trim();
    let mut chars = name.chars();
    let fine = chars.next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|rest| rest.is_ascii_alphanumeric() || rest == '_');
    fine.then(|| name.to_owned())
}

pub fn variables(folder: &Path, sources: &[Source]) -> Vec<String> {
    let texts = sources.iter().filter(|source| source.variables).filter_map(|source| source.whole(folder));
    let named: BTreeSet<String> = texts.flat_map(|text| text.lines().filter_map(variable).collect::<Vec<_>>()).collect();
    named.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(label: &str, path: &str, field: &str, lines: &str) -> Source {
        Source { label: label.into(), path: path.into(), field: field.into(), lines: lines.into(), variables: false }
    }

    #[test]
    fn a_project_shows_the_declared_files_and_its_instructions() {
        let folder = tempfile::tempdir().expect("dir");
        let write = |name: &str, text: &str| std::fs::write(folder.path().join(name), text).expect("write");
        write("tasks.json", r#"{"scripts":{"test":"run it"},"other":1}"#);
        write(brand::INSTRUCTIONS, "Read me first");
        std::fs::create_dir(folder.path().join("jobs")).expect("jobs");
        write("jobs/b.yml", "name: b\n  run: second\n");
        write("jobs/a.yml", "run: first\nname: a\n");
        let sources = [
            source("scripts", "tasks.json", "scripts", ""),
            source("absent field", "tasks.json", "nothing", ""),
            source("jobs", "jobs", "", "run:"),
            source("outside", "../secret", "", ""),
            source("blank", "", "", ""),
        ];
        let text = project(folder.path(), &sources);
        assert!(text.contains("### scripts\n{\"test\":\"run it\"}") && text.contains("Read me first"), "{text}");
        assert!(text.contains("### jobs\nrun: first\nrun: second"), "{text}");
        for left_out in ["absent field", "outside", "blank", "name: a"] {
            assert!(!text.contains(left_out), "{left_out}: {text}");
        }
        assert!(project(&folder.path().join("missing"), &sources).is_empty());
    }

    #[test]
    fn only_the_names_of_the_variables_are_read_and_their_file_never_becomes_evidence() {
        let folder = tempfile::tempdir().expect("dir");
        let text = "# note\nAPI_URL=https://x\nexport TOKEN=hunter2\n9BAD=1\nno value\n";
        std::fs::write(folder.path().join("settings"), text).expect("write");
        let sources = [Source { variables: true, ..source("settings", "settings", "", "") }];
        assert_eq!(variables(folder.path(), &sources), ["API_URL", "TOKEN"]);
        assert!(project(folder.path(), &sources).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_leaves_the_folder_is_not_followed() {
        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("secret"), "KEY=hunter2").expect("secret");
        let folder = tempfile::tempdir().expect("dir");
        for name in ["linked", brand::INSTRUCTIONS] {
            std::os::unix::fs::symlink(outside.path().join("secret"), folder.path().join(name)).expect("link");
        }
        std::os::unix::fs::symlink(outside.path(), folder.path().join("all")).expect("link");
        let sources = [source("a", "linked", "", ""), source("b", "all", "", ""), source("c", "all/secret", "", "")];
        assert!(project(folder.path(), &sources).is_empty());
    }

    #[test]
    fn the_platform_names_no_project_file_of_its_own() {
        assert!(sources().is_empty());
    }
}
