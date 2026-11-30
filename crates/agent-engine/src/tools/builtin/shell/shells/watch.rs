use std::time::{Duration, Instant};

use domain::inbox::Notice;

use super::{Shell, lock, refresh};
use crate::tools::inbox;

const EVERY: Duration = Duration::from_millis(500);
const SETTLING: Duration = Duration::from_millis(20);
const SETTLED_WITHIN: Duration = Duration::from_secs(2);
const BATCH: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Watch {
    End,
    Lines,
}

pub(crate) fn ended_source(id: &str) -> String {
    format!("{}{id}", domain::inbox::BACKGROUND_SOURCE)
}

fn settled(shell: &Shell, exited: &mut Option<Instant>) -> bool {
    shell.readers.iter().all(std::thread::JoinHandle::is_finished)
        || exited.get_or_insert_with(Instant::now).elapsed() >= SETTLED_WITHIN
}

pub(crate) fn watch(id: String, client: u64, what: Watch) {
    if let Some(shell) = lock().get_mut(&id) {
        shell.watched = true;
    }
    platform::named::spawn("shell-watch", move || {
        let mut seen: usize = 0;
        let mut partial = String::new();
        let mut exited = None;
        loop {
            std::thread::sleep(if exited.is_some() { SETTLING } else { EVERY });
            let ended = {
                let mut shells = lock();
                let Some(shell) = shells.get_mut(&id) else { return };
                let exit = refresh(shell).filter(|_| settled(shell, &mut exited));
                let new = {
                    let kept = platform::sync::Locked::locked(&*shell.output);
                    let dropped = shell.dropped.load(std::sync::atomic::Ordering::Relaxed);
                    let from = seen.saturating_sub(dropped).min(kept.len());
                    seen = dropped + kept.len();
                    String::from_utf8_lossy(&kept[from..]).into_owned()
                };
                tell(client, &id, what, &mut partial, &new, exit.as_deref().map(|exit| (exit, shell.command.as_str())));
                exit.is_some()
            };
            if ended {
                told(&id, what, seen);
                return;
            }
        }
    });
}

fn tell(client: u64, id: &str, what: Watch, partial: &mut String, new: &str, ended: Option<(&str, &str)>) {
    let source = match what {
        Watch::Lines => format!("monitor {id}"),
        Watch::End => ended_source(id),
    };
    if what == Watch::Lines {
        partial.push_str(new);
        let complete = partial.rfind('\n').map(|at| partial.drain(..=at).collect::<String>());
        let text = match (complete, ended.is_some()) {
            (Some(lines), false) => lines,
            (Some(lines), true) => format!("{lines}{}", std::mem::take(partial)),
            (None, true) => std::mem::take(partial),
            (None, false) => String::new(),
        };
        if !text.trim().is_empty() {
            inbox::push(client, Notice::new(&source, crate::tools::clip(text.trim_end(), BATCH)));
        }
    }
    if let Some((exit, command)) = ended {
        inbox::push(client, Notice::new(source, format!("`{command}` finished ({exit}).")));
    }
}

fn told(id: &str, what: Watch, seen: usize) {
    let mut shells = lock();
    let Some(shell) = shells.get_mut(id) else { return };
    shell.told = true;
    if what == Watch::Lines && seen >= shell.written() {
        shell.mark_read();
    }
    if shell.collected() {
        shells.remove(id);
    }
}
