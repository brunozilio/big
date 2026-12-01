use std::io::IsTerminal;
use std::path::{Path, PathBuf};

const SAFE: [&str; 8] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "submodule.recurse=false",
];

const INHERITED: [&str; 5] =
    ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES"];

pub fn redacted(text: &str) -> String {
    let mut shown = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        shown.push_str(before);
        let end = after.find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"').unwrap_or(after.len());
        rest = match after[..end].rfind('@') {
            Some(user) => &after[user + 1..],
            None => after,
        };
    }
    shown.push_str(rest);
    shown
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = platform::git::command(cwd);
    if std::io::stdin().is_terminal() {
        command.env("GIT_TERMINAL_PROMPT", "1");
    }
    for name in INHERITED {
        command.env_remove(name);
    }
    let output =
        command.args(SAFE).args(args).output().map_err(|error| format!("git could not be started: {error}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let said = redacted(String::from_utf8_lossy(&output.stderr).trim());
    Err(if said.is_empty() { format!("git failed ({})", output.status) } else { said })
}

fn shown(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| format!("{} is not a valid path", path.display()))
}

pub fn clone(source: &str, tree: &Path) -> Result<(), String> {
    let parent = tree.parent().unwrap_or(tree);
    let tree = shown(tree)?;
    git(parent, &["clone", "--quiet", "--template=", "--no-checkout", "--no-recurse-submodules", "--", source, tree])
        .map(drop)
}

pub fn commit_of(tree: &Path, reference: &str) -> Result<String, String> {
    let candidates = match reference {
        "" => vec!["HEAD".to_owned()],
        named => vec![format!("refs/remotes/origin/{named}"), named.to_owned()],
    };
    for candidate in candidates {
        let revision = format!("{candidate}^{{commit}}");
        if let Ok(commit) = git(tree, &["rev-parse", "--verify", "--quiet", "--end-of-options", &revision]) {
            return Ok(commit);
        }
    }
    Err(format!("Revision not found: {}", if reference.is_empty() { "HEAD" } else { reference }))
}

pub fn archived(tree: &Path, commit: &str, path: &str, to: &Path) -> Result<(), String> {
    let wanted = if path.is_empty() { commit.to_owned() } else { format!("{commit}:{path}") };
    git(tree, &["archive", "--format=tar.gz", "-o", shown(to)?, &wanted]).map(drop)
}

pub fn checkout(tree: &Path, commit: &str) -> Result<(), String> {
    git(tree, &["checkout", "--quiet", "--detach", commit]).map(drop)?;
    let kept = tree.join(".git");
    std::fs::remove_dir_all(&kept).map_err(|error| format!("{}: {error}", kept.display()))?;
    let root = tree.canonicalize().map_err(|error| format!("{}: {error}", tree.display()))?;
    contained(&root, &root)
}

fn contained(root: &Path, dir: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{}: {error}", dir.display());
    for entry in std::fs::read_dir(dir).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let kind = entry.file_type().map_err(failed)?;
        let path = entry.path();
        if kind.is_symlink() {
            let inside = path.canonicalize().is_ok_and(|found| found.starts_with(root));
            if !inside {
                let told: PathBuf = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                return Err(format!("{} is a link that leaves the repository", told.display()));
            }
        } else if kind.is_dir() {
            contained(root, &path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_never_shows_what_comes_before_the_host() {
        assert_eq!(redacted("fatal: https://u:p@h.test/x.git gone"), "fatal: https://h.test/x.git gone");
        assert_eq!(redacted("a ssh://git@h/x and 'https://t@h'"), "a ssh://h/x and 'https://h'");
        assert_eq!(redacted("https://h/a@b"), "https://h/a@b");
        assert_eq!(redacted("plain"), "plain");
    }
}
