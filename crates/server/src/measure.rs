use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use crate::drain::Work;
use crate::state::Ctx;

const NAME: &str = "load";
const MOST_SECONDS: u64 = 3600;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Measure {
    pub measure: &'static str,
    pub node: String,
    pub load: f64,
    pub work: usize,
    pub chats: usize,
    pub answering: usize,
    pub terminals: usize,
    pub items: usize,
    pub background: usize,
    pub capacity: usize,
    pub waiting: usize,
    pub waiting_seconds: i64,
    pub servers: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Queue {
    pub waiting: usize,
    pub longest_ms: i64,
    pub servers: usize,
}

fn shared_out(waiting: usize, servers: usize) -> f64 {
    let exact = f64::from(u32::try_from(waiting).unwrap_or(u32::MAX)) / f64::from(u32::try_from(servers.max(1)).unwrap_or(u32::MAX));
    (exact * 100.0).round() / 100.0
}

impl Measure {
    pub fn of(node: &str, work: Work, capacity: usize, queue: Queue) -> Measure {
        let total = work.total();
        Measure {
            measure: NAME,
            node: node.to_owned(),
            load: f64::from(u32::try_from(total).unwrap_or(u32::MAX)) + shared_out(queue.waiting, queue.servers),
            work: total,
            chats: work.chats,
            answering: work.answering,
            terminals: work.terminals,
            items: work.items,
            background: work.background,
            capacity,
            waiting: queue.waiting,
            waiting_seconds: queue.longest_ms / 1000,
            servers: queue.servers,
        }
    }

    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

fn taken(ctx: &Ctx) -> orchestrator::Result<Measure> {
    let orchestrator = &ctx.backend.orchestrator;
    let queued = orchestrator.queued()?;
    let queue = Queue {
        waiting: queued.len(),
        longest_ms: queued.first().map_or(0, |queued| queued.waited_ms),
        servers: orchestrator.servers()?,
    };
    Ok(Measure::of(ctx.backend.store.node(), Work::of(ctx), orchestrator.load().capacity, queue))
}

fn file(node: &str) -> Option<PathBuf> {
    let folder = Some(brand::load::MEASURE_FOLDER.trim()).filter(|folder| !folder.is_empty())?;
    Some(PathBuf::from(folder).join(format!("{node}.json")))
}

fn told(node: &str, line: &str) -> std::io::Result<()> {
    writeln!(std::io::stdout().lock(), "{line}")?;
    let Some(file) = file(node) else { return Ok(()) };
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let fresh = file.with_extension("new");
    std::fs::write(&fresh, format!("{line}\n"))?;
    std::fs::rename(fresh, file)
}

fn tell(ctx: &Ctx) {
    let measured = match taken(ctx) {
        Ok(measured) => measured,
        Err(error) => {
            tracing::warn!(%error, "how much this server does could not be measured");
            return;
        }
    };
    if ctx.drain.began() {
        return;
    }
    if let Err(error) = told(&measured.node, &measured.line()) {
        tracing::warn!(%error, "how much this server does could not be told");
    }
}

pub async fn tell_loop(ctx: Ctx) {
    let every = brand::load::MEASURE_SECONDS.seconds(0..=MOST_SECONDS, 0);
    if every == Duration::ZERO {
        return;
    }
    let mut began = ctx.drain.beginning();
    loop {
        tokio::select! {
            () = tokio::time::sleep(every) => {}
            _ = began.wait_for(|began| *began) => break,
        }
        let telling = Arc::clone(&ctx);
        if let Err(error) = tokio::task::spawn_blocking(move || tell(&telling)).await {
            tracing::error!(%error, "how much this server does could not be told");
        }
    }
    if let Some(file) = file(ctx.backend.store.node()) {
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_the_one_the_platforms_that_read_it_are_tested_with() {
        let work = Work { chats: 2, answering: 5, terminals: 1, items: 2, background: 1 };
        let busy = Measure::of("node-1", work, 8, Queue { waiting: 5, longest_ms: 42_900, servers: 2 });
        let idle = Measure::of("node-2", Work::default(), 0, Queue { waiting: 0, longest_ms: 0, servers: 1 });
        let lines = format!("{}\n{}\n", busy.line(), idle.line());
        assert_eq!(lines, include_str!("../tests/fixtures/measure.jsonl"));
    }

    #[test]
    fn what_waits_is_shared_out_so_that_the_average_of_the_servers_is_all_there_is_to_do() {
        let servers = 3;
        let measured = [4, 1, 0].map(|items| {
            let work = Work { items, ..Work::default() };
            Measure::of("n", work, 4, Queue { waiting: 6, longest_ms: 0, servers }).load
        });
        let sum: f64 = measured.iter().sum();
        assert!((sum - 11.0).abs() < 0.01, "{sum}");
    }
}
