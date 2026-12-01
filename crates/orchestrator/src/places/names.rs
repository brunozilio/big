use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const WORKTREES: &str = "worktrees";
pub const SCRATCH: &str = "scratch";
pub const WORKSPACES: &str = "workspaces";
const ROOTS: [(&str, usize); 3] = [(WORKTREES, 2), (SCRATCH, 2), (WORKSPACES, 3)];
const NOTES: &str = "places";
const MOST_SEGMENT: usize = 128;
const MOST_SHOWN: usize = 64;
const ROOM: &str = "saving";
const DISK: &str = "disk";
pub const SPACE: &str = "work-saves";
pub const SUPERSEDED: &str = "superseded";

pub fn path(data: &Path, name: &str) -> PathBuf {
    let mut path = data.to_path_buf();
    path.extend(name.split('/').map(segment));
    path
}

pub fn room(data: &Path) -> PathBuf {
    data.join(ROOM)
}

pub fn digest(name: &str) -> String {
    format!("{:x}", Sha256::digest(name.as_bytes())).chars().take(40).collect()
}

fn plain(path: &Path) -> Option<Vec<&str>> {
    path.components()
        .map(|part| match part {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect()
}

pub fn named(data: &Path, folder: &Path) -> Option<String> {
    let inside = folder.strip_prefix(data).map(Path::to_path_buf).ok().or_else(|| {
        let (data, folder) = (data.canonicalize().ok()?, folder.canonicalize().ok()?);
        folder.strip_prefix(data).map(Path::to_path_buf).ok()
    })?;
    let parts = plain(&inside)?;
    let (_, depth) = ROOTS.iter().find(|(root, _)| parts.first() == Some(root))?;
    (parts.len() >= *depth).then(|| parts[..*depth].join("/"))
}

pub fn tail(path: &Path) -> Option<String> {
    let parts = path.iter().map(|part| part.to_str()).collect::<Option<Vec<&str>>>()?;
    let at = parts.iter().rposition(|part| ROOTS.iter().any(|(root, _)| part == root))?;
    let (_, depth) = ROOTS.iter().find(|(root, _)| *root == parts[at])?;
    let name = parts.get(at..at + depth)?;
    (!name.contains(&"..")).then(|| name.join("/"))
}

pub fn clone_of(directory: &Path, id: &str) -> Option<String> {
    let name = directory.file_name()?.to_str()?;
    let owner = directory.parent()?.file_name()?.to_str()?;
    let root = directory.parent()?.parent()?.file_name()?.to_str()?;
    (name == id && root == WORKSPACES).then(|| format!("{WORKSPACES}/{owner}/{id}"))
}

fn segment(text: &str) -> String {
    let safe = |letter: char| letter.is_ascii_alphanumeric() || "-_:.@".contains(letter);
    if !text.is_empty() && text.len() <= MOST_SEGMENT && text.chars().all(safe) && !text.starts_with('.') {
        return text.to_owned();
    }
    let shown: String = crate::git::folder_for(text).chars().take(MOST_SHOWN).collect();
    format!("{shown}-{}", digest(text).chars().take(8).collect::<String>())
}

pub fn area(owner: &str) -> String {
    format!("{WORKSPACES}/{}", segment(owner))
}

pub fn workspace(owner: &str, id: &str) -> String {
    format!("{}/{}", area(owner), segment(id))
}

pub fn here(data: &Path, path: &Path) -> PathBuf {
    if path.starts_with(data) {
        return path.to_path_buf();
    }
    let Some(parts) = path.iter().map(|part| part.to_str()).collect::<Option<Vec<&str>>>() else {
        return path.to_path_buf();
    };
    let found = parts.iter().rposition(|part| ROOTS.iter().any(|(root, _)| part == root));
    match found {
        Some(at) if parts[at..].iter().all(|part| *part != "..") => {
            let mapped = data.join(parts[at..].join("/"));
            if mapped.exists() || !path.exists() { mapped } else { path.to_path_buf() }
        }
        _ => path.to_path_buf(),
    }
}

pub fn translated(value: &mut Value, roots: &[String], data: &Path) {
    match value {
        Value::String(text) => {
            for root in roots {
                if !text.contains(root.as_str()) {
                    continue;
                }
                for (folder, _) in ROOTS {
                    let to = data.join(folder);
                    *text = text.replace(&format!("{root}/{folder}/"), &format!("{}/", to.display()));
                }
            }
        }
        Value::Array(all) => all.iter_mut().for_each(|one| translated(one, roots, data)),
        Value::Object(fields) => fields.values_mut().for_each(|one| translated(one, roots, data)),
        _ => {}
    }
}

pub fn disk(data: &Path) -> std::io::Result<String> {
    let file = data.join(NOTES).join(DISK);
    for _ in 0..3 {
        if let Ok(known) = std::fs::read_to_string(&file)
            && !known.trim().is_empty()
        {
            return Ok(known.trim().to_owned());
        }
        std::fs::create_dir_all(data.join(NOTES))?;
        let made = uuid::Uuid::new_v4().simple().to_string();
        let temporary = data.join(NOTES).join(format!(".{made}"));
        std::fs::write(&temporary, &made)?;
        let kept = std::fs::hard_link(&temporary, &file);
        std::fs::remove_file(&temporary)?;
        if let Err(error) = kept
            && error.kind() != std::io::ErrorKind::AlreadyExists
        {
            std::fs::write(&file, &made)?;
        }
    }
    Err(std::io::Error::other("this server could not be named"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub place: String,
    pub number: i64,
    pub fingerprint: String,
    pub bringing: bool,
    pub brought: bool,
    pub aside: bool,
}

fn note_file(data: &Path, name: &str) -> PathBuf {
    data.join(NOTES).join(format!("{}.json", digest(name)))
}

pub fn note(data: &Path, name: &str) -> Option<Note> {
    let text = std::fs::read(note_file(data, name)).ok()?;
    serde_json::from_slice::<Note>(&text).ok().filter(|note| note.place == name)
}

pub fn notes(data: &Path) -> Vec<Note> {
    let listed = std::fs::read_dir(data.join(NOTES)).into_iter().flatten().flatten();
    listed.filter_map(|entry| serde_json::from_slice(&std::fs::read(entry.path()).ok()?).ok()).collect()
}

pub fn keep_note(data: &Path, note: &Note) -> std::io::Result<()> {
    std::fs::create_dir_all(data.join(NOTES))?;
    let text = serde_json::to_vec(note).map_err(std::io::Error::other)?;
    platform::atomic::write(&note_file(data, &note.place), &text).map(|_| ())
}

pub fn forget_note(data: &Path, name: &str) {
    let _ = std::fs::remove_file(note_file(data, name));
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_folder_of_this_server_has_a_name_that_is_the_same_on_another() {
        let data = Path::new("/srv/one");
        let name = |path: &str| named(data, Path::new(path));
        assert_eq!(name("/srv/one/worktrees/big_x--r1/src/a").as_deref(), Some("worktrees/big_x--r1"));
        assert_eq!(name("/srv/one/scratch/i1").as_deref(), Some("scratch/i1"));
        assert_eq!(name("/srv/one/workspaces/ana/r1/src").as_deref(), Some("workspaces/ana/r1"));
        assert_eq!(name("/srv/one/workspaces/ana"), None);
        assert_eq!(name("/home/ana/project"), None);
        assert_eq!(clone_of(Path::new("/srv/two/workspaces/ana/r1"), "r1").as_deref(), Some("workspaces/ana/r1"));
        assert_eq!(clone_of(Path::new("/home/ana/r1"), "r1"), None);
        assert_eq!(workspace("ana", "r1"), "workspaces/ana/r1");
        assert_eq!(workspace("group:a", "r1"), "workspaces/group:a/r1");
        assert!(!workspace("../x", "..").contains(".."));
        assert_eq!(tail(Path::new("/srv/one/worktrees/w/src")).as_deref(), Some("worktrees/w"));
        assert_eq!(tail(Path::new("/srv/one/worktrees")), None);
        assert_eq!(tail(Path::new("/srv/one/worktrees/..")), None);
    }

    #[test]
    fn no_name_whatever_it_holds_leaves_the_folder_of_the_data() {
        let data = Path::new("/srv/one");
        let long = "a".repeat(400);
        for bad in ["..", ".", "", "../../links/x", "/etc", "a/../../b", "a\\b", ".git", "a\0b", long.as_str()] {
            for name in [workspace("ana", bad), workspace(bad, "r1"), format!("{WORKSPACES}/{bad}"), bad.to_owned()] {
                let made = path(data, &name);
                assert!(made.starts_with(data) && made != data, "{name:?} became {}", made.display());
                let plain = |part: Component<'_>| matches!(part, Component::RootDir | Component::Normal(_));
                assert!(made.components().all(plain), "{}", made.display());
                assert!(made.iter().all(|part| part.len() <= 255), "{}", made.display());
            }
            assert_eq!(workspace("ana", bad).split('/').count(), 3, "{bad:?}");
        }
        assert_eq!(path(data, "workspaces/ana@x.test/r1"), Path::new("/srv/one/workspaces/ana@x.test/r1"));
        assert_eq!(path(data, "worktrees/big_x--r1"), Path::new("/srv/one/worktrees/big_x--r1"));
    }

    #[test]
    fn a_path_of_another_server_is_found_here_and_one_that_exists_is_left_alone() {
        let data = Path::new("/nowhere/two");
        assert_eq!(here(data, Path::new("/srv/one/worktrees/w/src/a.rs")), data.join("worktrees/w/src/a.rs"));
        assert_eq!(here(data, Path::new("/srv/one/worktrees/../../etc")), Path::new("/srv/one/worktrees/../../etc"));
        assert_eq!(here(data, Path::new("/home/ana/x")), Path::new("/home/ana/x"));
        let standing = std::env::temp_dir();
        assert_eq!(here(data, &standing), standing);
    }

    #[test]
    fn the_paths_of_another_server_inside_what_a_step_asks_are_those_of_this_one() {
        let mut asked = json!({ "cwd": "/srv/one/worktrees/w", "input": { "prompt": "see /srv/one/worktrees/w/a.rs and /srv/oneworktrees/x", "n": 1 }, "list": ["/srv/one/scratch/i1/x", "/srv/one/other/y"] });
        translated(&mut asked, &["/srv/one".to_owned()], Path::new("/opt/two"));
        assert_eq!(asked["cwd"], "/opt/two/worktrees/w");
        assert_eq!(asked["input"]["prompt"], "see /opt/two/worktrees/w/a.rs and /srv/oneworktrees/x");
        assert_eq!(asked["list"], json!(["/opt/two/scratch/i1/x", "/srv/one/other/y"]));
    }

    #[test]
    fn a_disk_keeps_its_name_and_its_notes() {
        let data = tempfile::tempdir().expect("data");
        let first = disk(data.path()).expect("disk");
        assert_eq!(disk(data.path()).expect("again"), first);
        let note_of = Note { place: "worktrees/w".into(), number: 3, ..Note::default() };
        keep_note(data.path(), &note_of).expect("kept");
        assert_eq!(note(data.path(), "worktrees/w"), Some(note_of.clone()));
        assert_eq!(notes(data.path()), [note_of]);
        forget_note(data.path(), "worktrees/w");
        assert_eq!(note(data.path(), "worktrees/w"), None);
    }
}
