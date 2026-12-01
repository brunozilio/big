use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Component, Path, PathBuf};

use crate::git::{Git, joined, path_of, pieces};
use crate::look::{Limits, common_dir};
use crate::manifest::{Kind, Manifest, Part};
use crate::save;
use crate::shadow::Shadow;
use crate::state;
use crate::{Problem, Result};

const SUPERSEDED: &str = concat!("refs/", brand::command!(), "/superseded");

#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub folder: &'a Path,
    pub repository: Option<&'a Path>,
    pub room: &'a Path,
    pub owner: &'a str,
    pub helper: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub manifest: Manifest,
    pub fingerprint: String,
}

pub fn restore(from: &Path, place: &Place<'_>, limits: &Limits<'_>) -> Result<Restored> {
    let (manifest, mut file) = save::read(from)?;
    if place.folder.exists() {
        return Err(Problem::Refused(format!("{} already exists", place.folder.display())));
    }
    platform::confine::passable_dir(place.room)?;
    for part in &manifest.parts {
        let pack = save::pack_in(&mut file, part.pack, place.room)?;
        put(part, place, pack)?;
    }
    let seen = crate::seen(place.folder, place.room, limits)?;
    let told = differences(&manifest.parts, &seen.manifest.parts);
    if !told.is_empty() {
        return Err(Problem::Refused(format!(
            "{} was put back different from what was saved: {}",
            place.folder.display(),
            told.join(", ")
        )));
    }
    Ok(Restored { manifest, fingerprint: seen.manifest.fingerprint })
}

fn branches(saved: &Part, found: &Part) -> bool {
    match saved.kind {
        Kind::Linked => {
            let own = |part: &Part| part.refs.iter().find(|(name, _)| Some(name) == saved.branch.as_ref()).cloned();
            own(saved) == own(found)
        }
        _ => {
            let heads = |part: &Part| -> Vec<(String, String)> {
                part.refs.iter().filter(|(name, _)| name.starts_with("refs/heads/")).cloned().collect()
            };
            heads(saved) == heads(found) && saved.refs.iter().all(|one| found.refs.contains(one))
        }
    }
}

fn differences(saved: &[Part], found: &[Part]) -> Vec<String> {
    let mut told = Vec::new();
    if saved.len() != found.len() {
        told.push(format!("{} repositories instead of {}", found.len(), saved.len()));
    }
    for (one, other) in saved.iter().zip(found) {
        let checks = [
            ("the commit", one.head == other.head),
            ("the branch", one.branch == other.branch),
            ("the branches", branches(one, other)),
            ("the stashes", one.stashes.iter().all(|kept| other.stashes.contains(kept))),
            ("the files", one.raw == other.raw && one.deleted == other.deleted),
            ("the index", one.staged == other.staged),
        ];
        told.extend(checks.iter().filter(|(_, same)| !same).map(|(name, _)| format!("{name} of {:?}", one.path)));
    }
    told
}

fn folder_of(part: &Part, root: &Path) -> Result<PathBuf> {
    let path = Path::new(&part.path);
    if !path.components().all(|piece| matches!(piece, Component::Normal(_))) {
        return Err(Problem::Refused(format!("{:?} is outside the folder", part.path)));
    }
    let mut at = root.to_path_buf();
    for piece in path.components() {
        at.push(piece);
        if std::fs::symlink_metadata(&at).is_ok_and(|found| found.file_type().is_symlink()) {
            return Err(Problem::Refused(format!("{} is a link", at.display())));
        }
    }
    Ok(at)
}

fn put(part: &Part, place: &Place<'_>, pack: File) -> Result<()> {
    let folder = folder_of(part, place.folder)?;
    match part.kind {
        Kind::Plain => plain(part, place, &folder, pack),
        Kind::Linked => {
            let repository = place
                .repository
                .ok_or_else(|| Problem::Refused("the repository of the folder is not on this server".into()))?;
            linked(part, place, (repository, &folder), pack)
        }
        Kind::Repository => {
            if part.path.is_empty() {
                platform::confine::dir_for(&folder, Some(place.owner))?;
            } else {
                crate::dir_like(&folder, place.folder)?;
            }
            match part.remote.as_deref().filter(|_| !part.needs.is_empty()) {
                Some(remote) => copied(part, place, &folder, remote)?,
                None => started(part, &folder)?,
            }
            fetched(&folder, part, pack)?;
            rebuilt(part, place, &folder)
        }
    }
}

fn started(part: &Part, folder: &Path) -> Result<()> {
    let format = format!("--object-format={}", if part.format.is_empty() { "sha1" } else { &part.format });
    let git = Git::at(folder);
    git.text(&["init", "--quiet", "--template=", format.as_str()])?;
    if let Some(remote) = part.remote.as_deref().filter(|remote| crate::reachable(remote)) {
        git.text(&["remote", "add", "origin", remote])?;
    }
    Ok(())
}

fn copied(part: &Part, place: &Place<'_>, folder: &Path, remote: &str) -> Result<()> {
    let mut args = crate::remote::route(remote)?;
    let git = Git::at(folder);
    let passing = crate::lending::Passing::of(&git, place.helper)?;
    args.extend(passing.args());
    args.extend(["clone", "--quiet", "--no-checkout"].map(str::to_owned));
    if crate::clone::may_be_partial() {
        args.push("--filter=blob:none".to_owned());
    }
    args.extend(["--", remote, "."].map(str::to_owned));
    git.text(&args)?;
    drop(passing);
    crate::lend(folder, place.helper)?;
    present(&git, &part.needs)?;
    let heads = git.maybe(&["for-each-ref", "--format=%(refname)", "refs/heads"]).unwrap_or_default();
    for name in heads.lines() {
        git.text(&["update-ref", "-d", name])?;
    }
    Ok(())
}

pub fn clear(folder: &Path) -> Result<()> {
    let git = Git::at(folder);
    if git.maybe(&["rev-parse", "--verify", "--quiet", "HEAD"]).is_some() {
        git.text(&["reset", "--quiet", "--hard"])?;
    }
    git.text(&["clean", "--quiet", "-d", "--force"]).map(|_| ())
}

pub fn catch_up(from: &Path, folder: &Path, room: &Path, over: bool) -> Result<()> {
    let (manifest, mut file) = save::read(from)?;
    let part = match manifest.parts.as_slice() {
        [only] if only.kind == Kind::Repository && only.clean => only,
        _ => return Err(Problem::Refused("the repository has changes that are not committed on another server".into())),
    };
    platform::confine::passable_dir(room)?;
    let git = Git::at(folder);
    present(&git, &part.needs)?;
    fetched(folder, part, save::pack_in(&mut file, part.pack, room)?)?;
    if over {
        clear(folder)?;
    }
    for (name, oid) in part.refs.iter().filter(|(name, _)| !name.starts_with("refs/remotes/")) {
        caught_up(&git, (name, oid), over)?;
    }
    if over { turned(&git, part) } else { Ok(()) }
}

fn caught_up(git: &Git, (name, oid): (&str, &str), over: bool) -> Result<()> {
    let older = |one: &str, other: &str| git.text(&["merge-base", "--is-ancestor", one, other]).is_ok();
    let place = git.maybe(&["for-each-ref", "--format=%(worktreepath)", name]);
    let known = git.maybe(&["rev-parse", "--verify", "--quiet", name]);
    if let Some(known) = known.filter(|known| known != oid && !older(known, oid)) {
        if older(oid, &known) {
            return Ok(());
        }
        let own = place.as_deref().is_none_or(|place| Path::new(place).canonicalize().ok() == git.dir().canonicalize().ok());
        if !over || !own {
            return Err(Problem::Refused(format!("{name} went two ways, here and on another server")));
        }
        let short = name.strip_prefix("refs/").unwrap_or(name);
        git.text(&["update-ref", &format!("{SUPERSEDED}/{short}/{known}"), &known])?;
        if place.is_some() {
            return git.text(&["reset", "--quiet", "--hard", oid]).map(|_| ());
        }
    }
    match place {
        Some(place) => Git::at(Path::new(&place)).text(&["merge", "--ff-only", "--quiet", oid]).map(|_| ()),
        None => git.text(&["update-ref", name, oid]).map(|_| ()),
    }
}

fn turned(git: &Git, part: &Part) -> Result<()> {
    let branch = git.maybe(&["symbolic-ref", "--quiet", "HEAD"]);
    match (&part.branch, &part.head) {
        (Some(wanted), _) if branch.as_ref() != Some(wanted) => {
            let short = wanted.strip_prefix("refs/heads/").unwrap_or(wanted);
            git.text(&["checkout", "--quiet", short, "--"]).map(|_| ())
        }
        (None, Some(head)) => git.text(&["checkout", "--quiet", "--detach", head]).map(|_| ()),
        _ => Ok(()),
    }
}

fn plain(part: &Part, place: &Place<'_>, folder: &Path, pack: File) -> Result<()> {
    if part.path.is_empty() {
        platform::confine::dir_for(folder, Some(place.owner))?;
    } else {
        crate::dir_like(folder, place.folder)?;
    }
    let shadow = Shadow::new(place.room, folder, "")?;
    shadow.git().read_from(&["index-pack", "--stdin"], pack)?;
    shadow.put(folder, "raw", &part.raw)
}

fn linked(part: &Part, place: &Place<'_>, (repository, folder): (&Path, &Path), pack: File) -> Result<()> {
    let git = Git::at(repository);
    present(&git, &part.needs)?;
    fetched(repository, part, pack)?;
    git.text(&["worktree", "prune"])?;
    let head = part.head.as_deref().ok_or_else(|| Problem::Refused("the saved folder has no commit".into()))?;
    free(&git, part)?;
    let at = folder.as_os_str();
    git.text(&[
        "worktree".as_ref(),
        "add".as_ref(),
        "--quiet".as_ref(),
        "--no-checkout".as_ref(),
        "--detach".as_ref(),
        at,
        head.as_ref(),
    ])?;
    rebuilt(part, place, folder)
}

fn free(git: &Git, part: &Part) -> Result<()> {
    let Some(branch) = part.branch.as_deref() else { return Ok(()) };
    let place = git.maybe(&["for-each-ref", "--format=%(worktreepath)", branch]);
    match place {
        Some(place) => Err(Problem::Refused(format!("{branch} is already in use in {place}"))),
        None => Ok(()),
    }
}

fn present(git: &Git, needs: &[String]) -> Result<()> {
    let lacking = |oid: &&String| git.maybe(&["cat-file", "-t", oid.as_str()]).is_none();
    for oid in needs.iter().filter(lacking) {
        let mut args = crate::remote::route_of(git)?;
        args.extend(["fetch", "--quiet", "origin", oid].map(str::to_owned));
        let _ = git.text(&args);
        if lacking(&oid) {
            return Err(Problem::Missing(oid.clone()));
        }
    }
    Ok(())
}

fn fetched(repository: &Path, part: &Part, pack: File) -> Result<()> {
    if part.pack > 0 {
        Git::at(repository).read_from(&["index-pack", "--stdin", "--fix-thin"], pack)?;
    }
    Git::at(repository).fed(&["hash-object", "-w", "--stdin"], Vec::new()).map(|_| ())
}

fn rebuilt(part: &Part, place: &Place<'_>, folder: &Path) -> Result<()> {
    let git = Git::at(folder);
    refs(&git, part)?;
    for (oid, told) in part.stashes.iter().rev() {
        let known = git.maybe(&["stash", "list", "--format=%H"]).unwrap_or_default();
        if !known.lines().any(|line| line == oid) {
            git.text(&["stash", "store", "--quiet", "--message", told, oid])?;
        }
    }
    for (name, value) in &part.config {
        git.text(&["config", "--local", name, value])?;
    }
    match (&part.branch, &part.head) {
        (Some(branch), _) => git.text(&["symbolic-ref", "HEAD", branch])?,
        (None, Some(head)) => git.text(&["update-ref", "--no-deref", "HEAD", head])?,
        (None, None) => String::new(),
    };
    let shadow = Shadow::new(place.room, folder, &part.format)?;
    shadow.borrowing(&common_dir(folder)?.join("objects"))?;
    if let Some(tree) = &part.state {
        let own = state::own_dir(folder)?;
        let named = shadow.git().text(&["ls-tree", "-r", "--name-only", tree])?;
        if let Some(odd) = named.lines().find(|name| !state::allowed(name)) {
            return Err(Problem::Refused(format!("{odd:?} is not part of a saved folder")));
        }
        shadow.put(&own, "state", tree)?;
    }
    unchanged(&git, &shadow, part)?;
    shadow.put(folder, "raw", &part.raw)
}

fn refs(git: &Git, part: &Part) -> Result<()> {
    for (name, oid) in &part.refs {
        if !name.starts_with("refs/heads/") && !name.starts_with("refs/tags/") && !name.starts_with("refs/remotes/") {
            return Err(Problem::Refused(format!("{name} is not a branch")));
        }
        let known = git.maybe(&["rev-parse", "--verify", "--quiet", name]);
        if let Some(known) = known.filter(|known| known != oid) {
            let older = git.text(&["merge-base", "--is-ancestor", &known, oid]).is_ok();
            if !older {
                let short = name.strip_prefix("refs/").unwrap_or(name);
                git.text(&["update-ref", &format!("{SUPERSEDED}/{short}/{known}"), &known])?;
            }
            if part.kind == Kind::Linked && part.branch.as_deref() != Some(name) && !older {
                continue;
            }
        }
        git.text(&["update-ref", name, oid])?;
    }
    Ok(())
}

fn unchanged(git: &Git, shadow: &Shadow, part: &Part) -> Result<()> {
    let deleted = shadow.git().bytes(&["cat-file", "blob", &part.deleted], None)?;
    let deleted = deleted.strip_suffix(b"\n").unwrap_or(&deleted);
    let raw = shadow.git().bytes(&["ls-tree", "-r", "--name-only", "-z", &part.raw], None)?;
    let skipped: BTreeSet<&[u8]> = pieces(deleted).chain(pieces(&raw)).collect();
    let index = git.bytes(&["ls-files", "--stage", "-z"], None)?;
    let mut wanted: Vec<&[u8]> = Vec::new();
    for entry in pieces(&index).filter(|entry| !entry.starts_with(b"160000")) {
        let mut sides = entry.splitn(2, |byte| *byte == b'\t');
        let (Some(told), Some(path)) = (sides.next(), sides.next()) else { continue };
        if told.ends_with(b" 0") && !skipped.contains(path) {
            wanted.push(path);
        }
    }
    if !wanted.is_empty() {
        git.fed(&["checkout-index", "--force", "--quiet", "-u", "-z", "--stdin"], joined(wanted))?;
    }
    for path in pieces(&index).filter(|entry| entry.starts_with(b"160000")) {
        let path = path.splitn(2, |byte| *byte == b'\t').nth(1).unwrap_or_default();
        let place = git.dir().join(path_of(path));
        if std::fs::create_dir(&place).is_ok() {
            platform::confine::give_like_parent(&place)?;
        }
    }
    Ok(())
}
