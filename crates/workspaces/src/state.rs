use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::git::Git;
use crate::look::common_dir;
use crate::manifest::Kind;
use crate::shadow::Shadow;

const FILES: [&str; 18] = [
    "MERGE_HEAD", "MERGE_MODE", "MERGE_MSG", "MERGE_RR", "MERGE_AUTOSTASH", "AUTO_MERGE", "CHERRY_PICK_HEAD",
    "REVERT_HEAD", "REBASE_HEAD", "ORIG_HEAD", "SQUASH_MSG", "COMMIT_EDITMSG", "BISECT_LOG", "BISECT_NAMES",
    "BISECT_START", "BISECT_TERMS", "BISECT_EXPECTED_REV", "info/sparse-checkout",
];
const FOLDERS: [&str; 3] = ["rebase-merge", "rebase-apply", "sequencer"];
const LASTING: [&str; 5] = ["ORIG_HEAD", "COMMIT_EDITMSG", "MERGE_RR", "info/sparse-checkout", SHALLOW];
const INDEX: &str = "index";
const SPLIT: &str = "sharedindex.";
const SHALLOW: &str = "shallow";
const MOST_FILES: usize = 5000;
const MOST_TOKENS: usize = 2000;
const MOST_READ: u64 = 4 * 1024 * 1024;

#[derive(Debug)]
pub(crate) struct State {
    pub tree: String,
    pub told: Vec<u8>,
    pub quiet: bool,
    pub tips: Vec<String>,
}

pub(crate) fn own_dir(folder: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(Git::at(folder).text(&["rev-parse", "--absolute-git-dir"])?))
}

fn walk(dir: &Path, name: &str, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(known) = entry.file_type() else { continue };
        let Some(inner) = entry.file_name().to_str().map(|inner| format!("{name}/{inner}")) else { continue };
        if found.len() >= MOST_FILES || inner.ends_with(".lock") {
            continue;
        }
        if known.is_dir() {
            walk(&entry.path(), &inner, found);
        } else if known.is_file() {
            found.push(inner);
        }
    }
}

fn plain_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|found| found.is_file())
}

fn plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|found| found.is_dir())
}

pub(crate) fn kept(git: &Git, shadow: &Shadow, kind: Kind, own: Option<&Path>) -> Result<State> {
    let dir = PathBuf::from(git.text(&["rev-parse", "--absolute-git-dir"])?);
    let mut names: Vec<String> =
        FILES.iter().filter(|name| plain_file(&dir.join(name))).map(|name| (*name).to_owned()).collect();
    for name in FOLDERS.iter().filter(|name| plain_dir(&dir.join(name))) {
        walk(&dir.join(name), name, &mut names);
    }
    if kind == Kind::Repository && plain_file(&dir.join(SHALLOW)) && dir.canonicalize()? == common_dir(git.dir())? {
        names.push(SHALLOW.to_owned());
    }
    names.sort();
    let quiet = names.iter().all(|name| LASTING.contains(&name.as_str()));
    let told = shadow.tree(&dir, "state", names.iter().map(String::as_bytes))?;
    if let Some(place) = own.and_then(Path::parent) {
        let tree = shadow.tree(place, "state", [INDEX.as_bytes()])?;
        let tips = mentioned(git, shadow, &told)?;
        return Ok(State { tree, told: told.into_bytes(), quiet, tips });
    }
    let mut index: Vec<String> = std::fs::read_dir(&dir)?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|name| name == INDEX || name.starts_with(SPLIT))
        .filter(|name| plain_file(&dir.join(name)))
        .collect();
    index.sort();
    let tree = shadow.tree(&dir, "state", index.iter().map(String::as_bytes))?;
    let tips = mentioned(git, shadow, &told)?;
    Ok(State { tree, told: told.into_bytes(), quiet, tips })
}

fn tokens(text: &str) -> BTreeSet<String> {
    let hexadecimal = |word: &&str| (7..=64).contains(&word.len()) && word.bytes().all(|byte| byte.is_ascii_hexdigit());
    text.split(|letter: char| !letter.is_ascii_alphanumeric()).filter(hexadecimal).map(str::to_owned).collect()
}

fn mentioned(real: &Git, shadow: &Shadow, tree: &str) -> Result<Vec<String>> {
    let git = shadow.git();
    let listed = git.text(&["ls-tree", "-r", "-l", tree])?;
    let mut words = BTreeSet::new();
    for line in listed.lines() {
        let mut fields = line.split_whitespace();
        let (Some(_), Some(_), Some(oid), Some(size)) = (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let named = line.rsplit('\t').next().unwrap_or_default();
        if size.parse::<u64>().is_ok_and(|size| size > MOST_READ) || named.ends_with("COMMIT_EDITMSG") {
            continue;
        }
        words.extend(tokens(&git.text(&["cat-file", "blob", oid])?));
    }
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let asked: String = words.into_iter().take(MOST_TOKENS).map(|word| format!("{word}\n")).collect();
    let answered = real.fed(&["cat-file", "--batch-check"], asked.into_bytes())?;
    let mut found = Vec::new();
    for line in answered.lines() {
        let mut fields = line.split(' ');
        if let (Some(oid), Some("commit" | "tree" | "blob" | "tag"), Some(_)) = (fields.next(), fields.next(), fields.next())
        {
            found.push(oid.to_owned());
        }
    }
    Ok(found)
}

pub(crate) fn allowed(name: &str) -> bool {
    let first = name.split('/').next().unwrap_or_default();
    let safe = !name.split('/').any(|part| part.is_empty() || part == "." || part == "..");
    safe && (FILES.contains(&name) || FOLDERS.contains(&first) || name == INDEX || name == SHALLOW || name.starts_with(SPLIT))
}
