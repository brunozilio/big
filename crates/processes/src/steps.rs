use std::fs::File;
use std::io;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Duration;

use platform::{Bounds, Ended};

use super::download::{self, Asked};
use super::install::{Archive, Fetch, Step};

const TIMEOUT: Duration = Duration::from_secs(10 * 60);
const OUTPUT: usize = 64 * 1024;

pub(crate) struct Watched<'a> {
    pub stop: &'a AtomicBool,
    pub received: &'a AtomicU64,
    pub kept: &'a Path,
    pub pace: download::Pace,
}

pub(crate) fn install(fetch: &dyn Fetch, steps: &[Step], home: &Path, program: &Path, watched: &Watched<'_>) -> Result<(), String> {
    let inside = program.strip_prefix(home).map_err(|_| "the program is outside its install".to_owned())?.to_path_buf();
    settle(home, &inside, |staging| {
        for step in steps {
            run_step(fetch, step, staging, &staging.join(&inside), watched)?;
        }
        executable(&staging.join(&inside))
    })
}

pub(crate) fn files_in(root: &Path, folder: &Path, found: &mut Vec<(String, u64)>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else { continue };
        if metadata.is_dir() {
            files_in(root, &path, found);
        } else if let Ok(inside) = path.strip_prefix(root) {
            let shown = inside.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            found.push((shown, metadata.len()));
        }
    }
}

fn target(staging: &Path, program: &Path, to: Option<&str>) -> Result<std::path::PathBuf, String> {
    let Some(to) = to else { return Ok(program.to_path_buf()) };
    let inside = super::install::relative(to).ok_or_else(|| format!("{to:?} is not a path inside the install"))?;
    Ok(staging.join(inside))
}

fn run_step(fetch: &dyn Fetch, step: &Step, staging: &Path, program: &Path, watched: &Watched<'_>) -> Result<(), String> {
    match step {
        Step::Download { url, sha256, archive, to, headers, bytes } => {
            let saved = target(staging, program, to.as_deref())?;
            if let Some(parent) = saved.parent() {
                std::fs::create_dir_all(parent).map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
            }
            let asked = Asked { url, sha256, headers, bytes: *bytes };
            let whole = download::whole(fetch, &asked, watched)?;
            unpack(&whole, *archive, staging, &saved).map_err(|error| format!("{url}: {error}"))
        }
        Step::Run { command, args, env } => {
            let found = super::process::which(command).ok_or_else(|| format!("it needs `{command}` on PATH"))?;
            let dir = staging.display().to_string();
            let put = |text: &String| text.replace("{dir}", &dir);
            let mut ran = platform::command(found);
            ran.args(args.iter().map(put)).envs(env.iter().map(|(key, value)| (key, put(value)))).current_dir(staging);
            run(&mut ran, watched.stop)
        }
    }
}

pub(crate) fn settle(home: &Path, program: &Path, fill: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let parent = home.parent().ok_or("the install folder has no parent")?;
    let name = home.file_name().ok_or("the install folder has no name")?.to_string_lossy();
    std::fs::create_dir_all(parent).map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    let unique = platform::unique();
    let staging = parent.join(format!(".{name}.partial-{unique}"));
    let replaced = parent.join(format!(".{name}.replaced-{unique}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|error| format!("cannot create {}: {error}", staging.display()))?;
    let placed = fill(&staging)
        .and_then(|()| place(&staging, home, program, &replaced))
        .and_then(|()| platform::confine::open_to_all(home).map_err(|error| error.to_string()));
    let _ = std::fs::remove_dir_all(&staging);
    placed
}

fn place(staging: &Path, home: &Path, program: &Path, replaced: &Path) -> Result<(), String> {
    let complete = || home.join(program).is_file();
    if complete() {
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(replaced);
    let _ = std::fs::rename(home, replaced);
    let moved = std::fs::rename(staging, home);
    let _ = std::fs::remove_dir_all(replaced);
    match moved {
        Err(error) if !complete() => Err(format!("cannot move the install into place: {error}")),
        _ => Ok(()),
    }
}

fn run(command: &mut Command, stop: &AtomicBool) -> Result<(), String> {
    let finished = platform::bounded::run(command, Bounds { timeout: TIMEOUT, max_output: OUTPUT, stop, input: None })
        .map_err(|error| error.to_string())?;
    match finished.ended {
        Ended::Exited(status) if status.success() => Ok(()),
        Ended::Exited(status) => Err(format!("{status}: {}", last_lines(&finished.stderr))),
        Ended::TimedOut => Err("it took longer than 10 minutes".into()),
        Ended::Stopped => Err("it was stopped".into()),
    }
}

fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(5)..].join("\n")
}

fn executable(program: &Path) -> Result<(), String> {
    let missing = |error: io::Error| format!("{} is missing after installing: {error}", program.display());
    let metadata = std::fs::metadata(program).map_err(missing)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = metadata.permissions();
        permissions.set_mode(permissions.mode() | 0o755);
        std::fs::set_permissions(program, permissions).map_err(missing)?;
    }
    #[cfg(not(unix))]
    let _ = metadata;
    Ok(())
}

fn unpack(whole: &Path, archive: Archive, staging: &Path, program: &Path) -> Result<(), String> {
    let saved = |error: io::Error| format!("cannot save the download: {error}");
    let open = || File::open(whole).map_err(saved);
    match archive {
        Archive::None => {
            let _ = std::fs::remove_file(program);
            if std::fs::hard_link(whole, program).is_err() {
                std::fs::copy(whole, program).map_err(saved)?;
            }
        }
        Archive::Gzip => {
            let mut body = flate2::read::GzDecoder::new(io::BufReader::new(open()?));
            io::copy(&mut body, &mut File::create(program).map_err(saved)?).map_err(saved)?;
        }
        Archive::Zip => zip::ZipArchive::new(open()?)
            .map_err(|error| format!("not a zip: {error}"))?
            .extract(staging)
            .map_err(|error| format!("cannot unpack: {error}"))?,
    }
    Ok(())
}

#[cfg(test)]
#[path = "steps_tests.rs"]
mod tests;
