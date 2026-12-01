use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use platform::file_lock::{Exclusive, Kept};
use platform::{Bounds, Ended};

use crate::{Problem, Result, is_repository, reachable, same};

const SAID: usize = 64 * 1024;
const HELPER: &str = "credential.helper";

#[derive(Debug, Clone, Copy)]
pub struct Clone<'a> {
    pub remote: &'a str,
    pub folder: &'a Path,
    pub owner: &'a str,
    pub helper: &'a str,
    pub partial: bool,
    pub within: Duration,
}

pub fn lend(folder: &Path, helper: &str) -> Result<()> {
    if helper.is_empty() || credential_helper(folder).as_deref() == Some(helper) {
        return Ok(());
    }
    crate::git::Git::at(folder).text(&["config", "--local", HELPER, helper]).map(|_| ())
}

pub fn credential_helper(folder: &Path) -> Option<String> {
    crate::git::Git::at(folder).maybe(&["config", "--local", "--get", HELPER])
}

pub fn cloned(asked: &Clone<'_>) -> Result<bool> {
    let Clone { remote, folder, owner, within, .. } = asked;
    if !reachable(remote) {
        return Err(Problem::Refused(format!("{} cannot be cloned", crate::without_secrets(remote))));
    }
    let parent = folder.parent().ok_or_else(|| Problem::Refused("the clone has no parent folder".into()))?;
    platform::confine::dir_for(parent, Some(owner))?;
    let held = Exclusive::within(folder, *within, Kept::OnlyWhileHeld)?;
    let _held = held.ok_or_else(|| Problem::TookLong("clone".into()))?;
    if is_repository(folder) {
        let known = crate::git::Git::at(folder).maybe(&["remote", "get-url", "origin"]).unwrap_or_default();
        if same(&known, remote) {
            return Ok(false);
        }
        return Err(Problem::Refused(format!("{} is a copy of another repository", folder.display())));
    }
    if std::fs::symlink_metadata(folder).is_ok() && std::fs::remove_dir(folder).is_err() {
        return Err(Problem::Refused(format!("{} exists and is not a copy of the repository", folder.display())));
    }
    let name = folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let making = parent.join(format!(".{name}.cloning-{}", uuid::Uuid::new_v4().simple()));
    let made = run(asked, parent, &making).and_then(|()| {
        lend(&making, asked.helper)?;
        Ok(std::fs::rename(&making, folder)?)
    });
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&making);
    }
    made.map(|()| true)
}

fn run(asked: &Clone<'_>, parent: &Path, making: &Path) -> Result<()> {
    let mut command = platform::git::command(parent);
    if !asked.helper.is_empty() {
        command.arg("-c").arg(format!("{HELPER}={}", asked.helper));
    }
    command.args(["clone", "--quiet"]);
    if asked.partial {
        command.arg("--filter=blob:none");
    }
    command.arg("--").arg(asked.remote).arg(making);
    let stop = AtomicBool::new(false);
    let bounds = Bounds { timeout: asked.within, max_output: SAID, stop: &stop, input: None };
    let done = platform::bounded::run(&mut command, bounds)?;
    match done.ended {
        Ended::Exited(status) if status.success() => Ok(()),
        Ended::Exited(_) => Err(Problem::Git { asked: "clone".into(), said: done.stderr.trim().to_owned() }),
        Ended::Stopped | Ended::TimedOut => Err(Problem::TookLong("clone".into())),
    }
}
