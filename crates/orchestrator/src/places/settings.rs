use std::time::Duration;

use brand::workspaces as keys;

const MEBIBYTE: u64 = 1 << 20;
const HOUR: u32 = 3600;
const DAY: u32 = 86_400;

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
    pub orphan: Duration,
    pub leftover: Duration,
    pub temporary: Duration,
    pub saves: usize,
    pub saves_stopping: usize,
    pub quiet: Duration,
    pub quiet_stopping: Duration,
    pub last_call: Duration,
    pub soon: Duration,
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
            orphan: keys::ORPHAN_HOURS.seconds(1..=87_600, 24) * HOUR,
            leftover: keys::LEFTOVER_HOURS.seconds(1..=87_600, 24) * HOUR,
            temporary: keys::TEMPORARY_DAYS.seconds(1..=3650, 7) * DAY,
            saves: keys::SAVES_AT_ONCE.count(1..=256, 2),
            saves_stopping: keys::SAVES_AT_ONCE_STOPPING.count(1..=256, 4),
            quiet: keys::QUIET_SECONDS.seconds(0..=3600, 10),
            quiet_stopping: keys::QUIET_STOPPING_SECONDS.seconds(0..=3600, 4),
            last_call: keys::LAST_CALL_SECONDS.seconds(0..=3600, 7),
            soon: keys::SOON_SECONDS.seconds(1..=3600, 8),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_file_keeps_the_usual_values() {
        let settings = Settings::from_config();
        let seconds = |days: u64| Duration::from_secs(days * 86_400);
        assert_eq!((settings.orphan, settings.leftover, settings.temporary), (seconds(1), seconds(1), seconds(7)));
        assert_eq!((settings.saves, settings.saves_stopping), (2, 4));
        let paces = [settings.quiet, settings.quiet_stopping, settings.last_call, settings.soon];
        assert_eq!(paces.map(|pace| pace.as_secs()), [10, 4, 7, 8]);
    }
}
