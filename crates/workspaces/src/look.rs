use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::git::{Git, joined, path_of, pieces};
use crate::manifest::{Excluded, Kind, Manifest, Part, VERSION};
use crate::shadow::Shadow;
use crate::state::{self, State};
use crate::{Problem, Result};

const SHOWN: usize = 200;
const LINK: &[u8] = b"160000";

pub struct Limits<'a> {
    pub bytes: u64,
    pub files: usize,
    pub secret: &'a (dyn Fn(&Path) -> bool + Send + Sync),
    pub others: &'a (dyn Fn(&str) -> bool + Send + Sync),
}

impl std::fmt::Debug for Limits<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Limits").field("bytes", &self.bytes).field("files", &self.files).finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub(crate) struct One {
    pub folder: PathBuf,
    pub part: Part,
    pub shadow: Shadow,
    pub tips: Vec<String>,
    pub without: Vec<String>,
}

#[derive(Debug)]
pub struct Seen {
    pub(crate) parts: Vec<One>,
    pub manifest: Manifest,
    pub bytes: u64,
}

#[derive(Debug, Default)]
struct Found {
    raw: Vec<Vec<u8>>,
    deleted: Vec<Vec<u8>>,
    nested: Vec<Vec<u8>>,
    excluded: Excluded,
    staged: Vec<Vec<u8>>,
}

#[derive(Debug, Default)]
struct Spent {
    bytes: u64,
    files: usize,
}

struct Looking<'a> {
    root: PathBuf,
    room: &'a Path,
    limits: &'a Limits<'a>,
    spent: Spent,
    parts: Vec<One>,
}

impl Seen {
    pub fn pristine(&self) -> bool {
        self.manifest.pristine()
    }
}

pub fn seen(folder: &Path, room: &Path, limits: &Limits<'_>) -> Result<Seen> {
    let root = folder.canonicalize()?;
    if !root.is_dir() {
        return Err(Problem::Refused(format!("{} is not a folder", root.display())));
    }
    let mut looking = Looking { root: root.clone(), room, limits, spent: Spent::default(), parts: Vec::new() };
    looking.look(&root, None)?;
    let parts: Vec<Part> = looking.parts.iter().map(|one| one.part.clone()).collect();
    let manifest = Manifest { version: VERSION, fingerprint: fingerprint(&parts), parts };
    Ok(Seen { parts: looking.parts, manifest, bytes: looking.spent.bytes })
}

fn fingerprint(parts: &[Part]) -> String {
    let told: Vec<_> = parts
        .iter()
        .map(|part| {
            (
                (&part.path, part.kind, &part.head, &part.branch, &part.refs),
                (&part.stashes, &part.raw, &part.deleted, &part.staged),
            )
        })
        .collect();
    let text = serde_json::to_vec(&told).unwrap_or_default();
    format!("{:x}", Sha256::digest(text))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn inside(path: &[u8], nested: &[Vec<u8>]) -> bool {
    nested.iter().any(|folder| {
        path == folder.as_slice() || (path.starts_with(folder) && path.get(folder.len()) == Some(&b'/'))
    })
}

fn bare(path: &[u8]) -> Vec<u8> {
    path.strip_suffix(b"/").unwrap_or(path).to_vec()
}

fn kind(folder: &Path, git: &Git) -> Result<Kind> {
    if std::fs::symlink_metadata(folder.join(".git")).is_err() {
        return Ok(Kind::Plain);
    }
    let broken = || Problem::Refused(format!("the repository in {} is broken", folder.display()));
    let told = git.text(&["rev-parse", "--show-toplevel", "--absolute-git-dir", "--git-common-dir"]);
    let told = told.map_err(|_| broken())?;
    let mut lines = told.lines();
    let (Some(top), Some(own), Some(common)) = (lines.next(), lines.next(), lines.next()) else { return Err(broken()) };
    if Path::new(top).canonicalize()? != folder {
        return Err(broken());
    }
    let (own, common) = (Path::new(own).canonicalize()?, folder.join(common).canonicalize()?);
    Ok(if own == common { Kind::Repository } else { Kind::Linked })
}

pub(crate) fn common_dir(folder: &Path) -> Result<PathBuf> {
    let told = Git::at(folder).text(&["rev-parse", "--git-common-dir"])?;
    Ok(folder.join(told).canonicalize()?)
}

impl Looking<'_> {
    fn look(&mut self, folder: &Path, within: Option<&Path>) -> Result<()> {
        let most = brand::workspaces::REPOSITORIES_MOST.count(1..=10_000, 64);
        if self.parts.len() >= most {
            return Err(Problem::Refused(format!("more than {most} repositories in one folder")));
        }
        let git = Git::at(folder);
        let kind = match kind(folder, &git)? {
            Kind::Linked if within.is_some_and(|parent| common_dir(parent).ok() != common_dir(folder).ok()) => {
                Kind::Repository
            }
            kind => kind,
        };
        let path = folder.strip_prefix(&self.root).unwrap_or(Path::new(""));
        let path = path.to_str().ok_or_else(|| Problem::Refused(format!("{} has no plain name", folder.display())))?;
        let mut part = Part { path: path.to_owned(), kind, ..Part::default() };
        let nested = match kind {
            Kind::Plain => self.plain(folder, part)?,
            Kind::Linked | Kind::Repository => {
                part.format = git.maybe(&["rev-parse", "--show-object-format"]).unwrap_or_default();
                self.repository(folder, &git, part)?
            }
        };
        for name in nested {
            let below = folder.join(path_of(&name));
            let there = below.canonicalize()?;
            if there.starts_with(&self.root) && std::fs::symlink_metadata(&below)?.is_dir() {
                self.look(&there, Some(folder))?;
            }
        }
        Ok(())
    }

    fn spend(&mut self, folder: &Path, raw: &[Vec<u8>]) -> Result<()> {
        self.spent.files += raw.len();
        if self.spent.files > self.limits.files {
            return Err(Problem::TooMany { files: self.spent.files, most: self.limits.files });
        }
        for path in raw {
            let size = std::fs::symlink_metadata(folder.join(path_of(path))).map_or(0, |found| found.len());
            self.spent.bytes = self.spent.bytes.saturating_add(size);
        }
        if self.spent.bytes > self.limits.bytes {
            return Err(Problem::TooBig { bytes: self.spent.bytes, most: self.limits.bytes });
        }
        Ok(())
    }

    fn unless_secret(&self, folder: &Path, path: &[u8], found: &mut Found) {
        let place = folder.join(path_of(path));
        if (self.limits.secret)(&place) {
            found.excluded.secret.push(String::from_utf8_lossy(path).into_owned());
        } else {
            found.raw.push(path.to_vec());
        }
    }

    fn plain(&mut self, folder: &Path, mut part: Part) -> Result<Vec<Vec<u8>>> {
        let shadow = Shadow::new(self.room, folder, "")?;
        let git = shadow.over(folder, "raw");
        let mut found = Found::default();
        let listed = git.bytes(&["ls-files", "--others", "--exclude-standard", "-z"], None)?;
        for path in pieces(&listed) {
            if path.ends_with(b"/") {
                found.nested.push(bare(path));
            } else {
                self.unless_secret(folder, path, &mut found);
            }
        }
        ignored(&git, &mut found)?;
        self.spend(folder, &found.raw)?;
        part.raw = shadow.tree(folder, "raw", found.raw.iter().map(Vec::as_slice))?;
        part.deleted = blob(&shadow, &[])?;
        part.excluded = found.excluded;
        let tips = vec![part.raw.clone(), part.deleted.clone()];
        self.parts.push(One { folder: folder.to_path_buf(), part, shadow, tips, without: Vec::new() });
        Ok(found.nested)
    }

    fn repository(&mut self, folder: &Path, git: &Git, mut part: Part) -> Result<Vec<Vec<u8>>> {
        let shadow = Shadow::new(self.room, folder, &part.format)?;
        let mut found = self.changed(folder, git)?;
        ignored(git, &mut found)?;
        self.spend(folder, &found.raw)?;
        part.raw = shadow.tree(folder, "raw", found.raw.iter().map(Vec::as_slice))?;
        found.deleted.sort();
        part.deleted = blob(&shadow, &found.deleted)?;
        part.head = git.maybe(&["rev-parse", "--verify", "--quiet", "HEAD"]);
        part.branch = git.maybe(&["symbolic-ref", "--quiet", "HEAD"]);
        part.remote = git.maybe(&["remote", "get-url", "origin"]).map(|url| crate::without_secrets(&url));
        part.refs = refs(folder, git, &part, self.limits)?;
        part.stashes = stashes(git, &part)?;
        part.config = config(git, &part);
        let own_index = without_secrets(git, &shadow, part.head.is_some(), &found.staged)?;
        let State { tree, told, quiet, mut tips } = state::kept(git, &shadow, part.kind, own_index.as_deref())?;
        part.state = Some(tree);
        let indexed = own_index.as_ref().map_or_else(|| git.clone(), |index| git.clone().with("GIT_INDEX_FILE", index));
        let index = indexed.bytes(&["ls-files", "--stage", "-v", "-z"], None)?;
        part.staged = digest(&[index.as_slice(), &told].concat());
        tips.extend([part.raw.clone(), part.deleted.clone()]);
        tips.extend(part.state.clone());
        tips.extend(part.head.clone());
        tips.extend(part.refs.iter().map(|(_, oid)| oid.clone()));
        tips.extend(part.stashes.iter().map(|(oid, _)| oid.clone()));
        let added = staged(&indexed, part.head.is_some())?;
        part.clean = quiet && found.raw.is_empty() && found.deleted.is_empty() && part.stashes.is_empty() && added.is_empty();
        part.pushed = part.branch.is_some()
            && git.maybe(&["rev-list", "--max-count=1", "--branches", "HEAD", "--not", "--remotes"]).is_none();
        tips.extend(added);
        tips.retain(|oid| !empty(oid));
        let without = without(git, &part);
        part.needs = needs(git, &tips, &without)?;
        part.excluded = found.excluded;
        self.parts.push(One { folder: folder.to_path_buf(), part, shadow, tips, without });
        Ok(found.nested)
    }

    fn changed(&self, folder: &Path, git: &Git) -> Result<Found> {
        let mut found = Found { nested: linked_below(folder, git)?, ..Found::default() };
        let index = git.bytes(&["ls-files", "--stage", "-z"], None)?;
        for entry in pieces(&index).filter(|entry| entry.starts_with(LINK)) {
            let path = entry.splitn(2, |byte| *byte == b'\t').nth(1).unwrap_or_default();
            if folder.join(path_of(path)).join(".git").exists() && !inside(path, &found.nested) {
                found.nested.push(path.to_vec());
            }
        }
        let listed = git.bytes(&["status", "--porcelain=v2", "-z", "--untracked-files=all", "--no-renames"], None)?;
        for entry in pieces(&listed) {
            self.entry(folder, entry, &mut found);
        }
        self.unwatched(folder, git, &mut found)?;
        Ok(found)
    }

    fn entry(&self, folder: &Path, entry: &[u8], found: &mut Found) {
        let field = |count: usize| entry.splitn(count, |byte| *byte == b' ').last().unwrap_or_default();
        let (path, on_disk, changed) = match entry.first() {
            Some(b'?') => {
                let path = field(2);
                if inside(&bare(path), &found.nested) {
                    return;
                }
                if path.ends_with(b"/") {
                    found.nested.push(bare(path));
                } else {
                    self.unless_secret(folder, path, found);
                }
                return;
            }
            Some(b'1' | b'u') if self.holds_secret(folder, entry, found) => return,
            Some(b'1') => (field(9), entry.split(|byte| *byte == b' ').nth(5), entry.get(3) != Some(&b'.')),
            Some(b'u') => (field(11), entry.split(|byte| *byte == b' ').nth(6), true),
            _ => return,
        };
        if !changed || on_disk == Some(LINK) || inside(path, &found.nested) {
            return;
        }
        if on_disk.is_none_or(|mode| mode.iter().all(|digit| *digit == b'0')) {
            found.deleted.push(path.to_vec());
        } else {
            found.raw.push(path.to_vec());
        }
    }

    fn holds_secret(&self, folder: &Path, entry: &[u8], found: &mut Found) -> bool {
        let unmerged = entry.first() == Some(&b'u');
        let path = entry.splitn(if unmerged { 11 } else { 9 }, |byte| *byte == b' ').last().unwrap_or_default();
        if inside(path, &found.nested) || !(self.limits.secret)(&folder.join(path_of(path))) {
            return false;
        }
        if unmerged || entry.get(2) != Some(&b'.') {
            found.staged.push(path.to_vec());
        } else if entry.get(3) == Some(&b'D') {
            return false;
        }
        found.excluded.secret.push(String::from_utf8_lossy(path).into_owned());
        true
    }

    fn unwatched(&self, folder: &Path, git: &Git, found: &mut Found) -> Result<()> {
        let tagged = git.bytes(&["ls-files", "-v", "-z"], None)?;
        let known: BTreeSet<&[u8]> = found.raw.iter().chain(&found.deleted).map(Vec::as_slice).collect();
        let mut more = Vec::new();
        for entry in pieces(&tagged) {
            let hidden = entry.first().is_some_and(|tag| tag.is_ascii_lowercase() || *tag == b'S');
            let path = entry.get(2..).unwrap_or_default();
            if hidden && !known.contains(path) {
                more.push(path.to_vec());
            }
        }
        for path in more {
            let there = std::fs::symlink_metadata(folder.join(path_of(&path))).is_ok_and(|found| !found.is_dir());
            if there { self.unless_secret(folder, &path, found) } else { found.deleted.push(path) }
        }
        Ok(())
    }
}

fn without_secrets(git: &Git, shadow: &Shadow, born: bool, staged: &[Vec<u8>]) -> Result<Option<PathBuf>> {
    if staged.is_empty() {
        return Ok(None);
    }
    let index = shadow.own_index()?;
    std::fs::copy(state::own_dir(git.dir())?.join("index"), &index)?;
    platform::confine::give_like_parent(&index)?;
    let own = git.clone().with("GIT_INDEX_FILE", &index);
    own.text(&["update-index", "--no-split-index"])?;
    let args: &[&str] = if born {
        &["reset", "--quiet", "--pathspec-from-file=-", "--pathspec-file-nul", "HEAD"]
    } else {
        &["update-index", "--force-remove", "-z", "--stdin"]
    };
    let literal = own.with("GIT_LITERAL_PATHSPECS", "1");
    literal.fed(args, joined(staged.iter().map(Vec::as_slice)))?;
    Ok(Some(index))
}

fn empty(oid: &str) -> bool {
    const EMPTY: [&str; 2] = [
        "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391",
        "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813",
    ];
    EMPTY.contains(&oid)
}

fn blob(shadow: &Shadow, paths: &[Vec<u8>]) -> Result<String> {
    let mut text = joined(paths.iter().map(Vec::as_slice));
    text.extend_from_slice(b"\n");
    shadow.git().fed(&["hash-object", "-w", "--stdin"], text)
}

fn ignored(git: &Git, found: &mut Found) -> Result<()> {
    let listed =
        git.bytes(&["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"], None)?;
    for path in pieces(&listed).filter(|path| !inside(&bare(path), &found.nested)) {
        if found.excluded.ignored.len() < SHOWN {
            found.excluded.ignored.push(String::from_utf8_lossy(path).into_owned());
        } else {
            found.excluded.more += 1;
        }
    }
    Ok(())
}

fn linked_below(folder: &Path, git: &Git) -> Result<Vec<Vec<u8>>> {
    let listed = git.bytes(&["worktree", "list", "--porcelain", "-z"], None)?;
    let mut found = Vec::new();
    for line in pieces(&listed).filter_map(|line| line.strip_prefix(b"worktree ")) {
        let Ok(place) = path_of(line).canonicalize() else { continue };
        if let Ok(below) = place.strip_prefix(folder)
            && !below.as_os_str().is_empty()
        {
            found.push(below.as_os_str().as_encoded_bytes().to_vec());
        }
    }
    let mut outer: Vec<Vec<u8>> = Vec::new();
    found.sort();
    for path in found {
        if !inside(&path, &outer) {
            outer.push(path);
        }
    }
    Ok(outer)
}

fn refs(folder: &Path, git: &Git, part: &Part, limits: &Limits<'_>) -> Result<Vec<(String, String)>> {
    let spaces: &[&str] = match part.kind {
        Kind::Linked => &["refs/heads"],
        _ if part.from_remote() => &["refs/heads", "refs/tags"],
        _ => &["refs/heads", "refs/tags", "refs/remotes"],
    };
    let mut args = vec!["for-each-ref", "--format=%(refname)%00%(objectname)%00%(symref)%00%(worktreepath)"];
    args.extend(spaces);
    let listed = git.text(&args)?;
    let mut found = Vec::new();
    for line in listed.lines() {
        let mut fields = line.split('\0');
        let (Some(name), Some(oid), Some(symref), Some(place)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if symref.is_empty() && wanted(folder, git, part, limits, (name, oid, place)) {
            found.push((name.to_owned(), oid.to_owned()));
        }
    }
    Ok(found)
}

fn wanted(
    folder: &Path,
    git: &Git,
    part: &Part,
    limits: &Limits<'_>,
    (name, oid, place): (&str, &str, &str),
) -> bool {
    if part.branch.as_deref() == Some(name) {
        return true;
    }
    if part.kind != Kind::Linked {
        let short = name.strip_prefix("refs/heads/");
        return !(part.path.is_empty() && short.is_some_and(|short| (limits.others)(short)));
    }
    if !place.is_empty() {
        return Path::new(place).canonicalize().is_ok_and(|place| place == folder);
    }
    let short = name.strip_prefix("refs/heads/").unwrap_or(name);
    if (limits.others)(short) {
        return false;
    }
    git.maybe(&["rev-list", "--max-count=1", oid, "--not", "--remotes"]).is_some()
}

fn stashes(git: &Git, part: &Part) -> Result<Vec<(String, String)>> {
    if git.maybe(&["rev-parse", "--verify", "--quiet", "refs/stash"]).is_none() {
        return Ok(Vec::new());
    }
    let listed = git.text(&["stash", "list", "--format=%H%x00%gs"])?;
    let branch = part.branch.as_deref().and_then(|name| name.strip_prefix("refs/heads/")).unwrap_or("(no branch)");
    let own = |told: &str| ["WIP on ", "On "].iter().any(|start| told.starts_with(&format!("{start}{branch}:")));
    Ok(listed
        .lines()
        .filter_map(|line| line.split_once('\0'))
        .filter(|(_, told)| part.kind != Kind::Linked || own(told))
        .map(|(oid, told)| (oid.to_owned(), told.to_owned()))
        .collect())
}

const SETTINGS: &str = r"^(user\.(name|email)|core\.(autocrlf|eol|filemode|ignorecase|symlinks))$";

fn config(git: &Git, part: &Part) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut read = |pattern: &str| {
        let listed = git.bytes(&["config", "--local", "-z", "--get-regexp", pattern], None).unwrap_or_default();
        for entry in pieces(&listed) {
            let text = String::from_utf8_lossy(entry).into_owned();
            if let Some((name, value)) = text.split_once('\n') {
                found.push((name.to_owned(), value.to_owned()));
            }
        }
    };
    read(SETTINGS);
    if part.kind == Kind::Repository {
        read(r"^branch\..*\.(remote|merge)$");
    } else if let Some(branch) = part.branch.as_deref().and_then(|name| name.strip_prefix("refs/heads/")) {
        for field in ["remote", "merge"] {
            let name = format!("branch.{branch}.{field}");
            found.extend(git.maybe(&["config", "--local", "--get", &name]).map(|value| (name, value)));
        }
    }
    found
}

fn staged(git: &Git, born: bool) -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let hex = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    if born {
        let listed = git.bytes(&["diff-index", "--cached", "--raw", "--no-renames", "--no-abbrev", "-z", "HEAD"], None)?;
        for entry in pieces(&listed).filter(|entry| entry.starts_with(b":")) {
            let fields: Vec<&[u8]> = entry.split(|byte| *byte == b' ').collect();
            if let (Some(mode), Some(oid)) = (fields.get(1), fields.get(3))
                && *mode != LINK
            {
                found.insert(hex(oid));
            }
        }
    }
    let listed = if born { vec!["ls-files", "--unmerged", "-z"] } else { vec!["ls-files", "--stage", "-z"] };
    let listed = git.bytes(&listed, None)?;
    for entry in pieces(&listed).filter(|entry| !entry.starts_with(LINK)) {
        found.extend(entry.split(|byte| *byte == b' ').nth(1).map(hex));
    }
    found.retain(|oid| oid.bytes().any(|digit| digit != b'0'));
    Ok(found)
}

fn without(git: &Git, part: &Part) -> Vec<String> {
    if part.kind == Kind::Plain || !part.from_remote() {
        return Vec::new();
    }
    let usual = git.maybe(&["rev-parse", "--verify", "--quiet", "refs/remotes/origin/HEAD^{commit}"]);
    if let Some(usual) = usual {
        return vec![usual];
    }
    let listed = git.maybe(&["for-each-ref", "--format=%(objectname)", "refs/remotes/origin"]).unwrap_or_default();
    listed.lines().map(str::to_owned).collect()
}

fn needs(git: &Git, tips: &[String], without: &[String]) -> Result<Vec<String>> {
    if without.is_empty() {
        return Ok(Vec::new());
    }
    let listed: String = tips.iter().map(|tip| format!("{tip}\n")).collect();
    let answered = git.fed(&["cat-file", "--batch-check=%(objectname) %(objecttype)"], listed.into_bytes())?;
    let mut asked = String::new();
    for tip in answered.lines().filter_map(|line| line.strip_suffix(" commit")) {
        asked.push_str(tip);
        asked.push('\n');
    }
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    for tip in without {
        asked.push('^');
        asked.push_str(tip);
        asked.push('\n');
    }
    let listed = git.fed(&["rev-list", "--boundary", "--stdin"], asked.into_bytes())?;
    let mut found: BTreeSet<String> = listed.lines().filter_map(|line| line.strip_prefix('-')).map(str::to_owned).collect();
    if found.is_empty() {
        found.extend(without.iter().cloned());
    }
    Ok(found.into_iter().collect())
}
