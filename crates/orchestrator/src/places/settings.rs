use std::time::Duration;

use brand::workspaces as keys;

const MEBIBYTE: u64 = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub every: Option<Duration>,
    pub bytes: u64,
    pub files: usize,
    pub wait: Duration,
    pub drain: Duration,
    pub partial: bool,
    pub clone: Duration,
    pub sweep: Option<Duration>,
    pub idle: Duration,
    pub disk: Option<u64>,
    pub keep: Duration,
}

fn number(text: &str, fallback: u64) -> u64 {
    text.trim().parse().unwrap_or(fallback)
}

fn some_seconds(text: &str, fallback: u64) -> Option<Duration> {
    Some(number(text, fallback)).filter(|seconds| *seconds > 0).map(Duration::from_secs)
}

impl Settings {
    pub fn from_config() -> Settings {
        Settings {
            every: some_seconds(keys::SAVE_SECONDS.get(), 120),
            bytes: number(keys::SAVE_MOST_MB.get(), 512).saturating_mul(MEBIBYTE),
            files: usize::try_from(number(keys::SAVE_MOST_FILES.get(), 50_000)).unwrap_or(usize::MAX),
            wait: Duration::from_secs(number(keys::WAIT_SECONDS.get(), 600)),
            drain: Duration::from_secs(number(keys::DRAIN_SECONDS.get(), 12)),
            partial: keys::CLONE.get().trim() == "partial",
            clone: Duration::from_secs(number(keys::CLONE_SECONDS.get(), 1800).max(1)),
            sweep: some_seconds(keys::SWEEP_SECONDS.get(), 600),
            idle: Duration::from_secs(number(keys::IDLE_HOURS.get(), 24).saturating_mul(3600)),
            disk: Some(number(keys::DISK_MOST_GB.get(), 0).saturating_mul(1024 * MEBIBYTE)).filter(|most| *most > 0),
            keep: Duration::from_secs(number(keys::KEEP_DAYS.get(), 30).max(1).saturating_mul(86_400)),
        }
    }
}
