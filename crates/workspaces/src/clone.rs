use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use platform::file_lock::{Exclusive, Kept};
use platform::{Bounds, Ended};

use crate::lending::{Passing, lend_as};
use crate::{Problem, Result, is_repository, same};

const SAID: usize = 64 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct Clone<'a> {
    pub remote: &'a str,
    pub folder: &'a Path,
    pub owner: &'a str,
    pub helper: &'a str,
    pub partial: bool,
    pub within: Duration,
}

pub fn cloned(asked: &Clone<'_>) -> Result<bool> {
    let Clone { remote, folder, owner, within, .. } = asked;
    let route = crate::remote::route(remote)?;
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
    let made = run(asked, &route, (parent, &making)).and_then(|()| {
        lend_as(&making, folder, asked.helper)?;
        Ok(std::fs::rename(&making, folder)?)
    });
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&making);
    }
    made.map(|()| true)
}

pub(crate) fn may_be_partial() -> bool {
    !brand::tenants::several()
}

fn run(asked: &Clone<'_>, route: &[String], (parent, making): (&Path, &Path)) -> Result<()> {
    let git = crate::git::Git::at(parent);
    let passing = Passing::of(&git, asked.helper)?;
    let mut command = git.command(route);
    command.args(passing.args()).args(["clone", "--quiet"]);
    if asked.partial && may_be_partial() {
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
