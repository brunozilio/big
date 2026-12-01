use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub connect: Duration,
    pub silent: Duration,
    pub keepalive: Duration,
    pub idle_check: Duration,
    pub ping: Duration,
    pub wait: Duration,
    pub lock: Duration,
    pub idle_transaction: Duration,
    pub read: Duration,
    pub write: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(5),
            silent: Duration::from_secs(10),
            keepalive: Duration::from_secs(10),
            idle_check: Duration::from_secs(15),
            ping: Duration::from_secs(10),
            wait: Duration::from_secs(30),
            lock: Duration::from_secs(30),
            idle_transaction: Duration::from_secs(120),
            read: Duration::from_secs(120),
            write: Duration::ZERO,
        }
    }
}

impl Limits {
    pub(crate) fn session(&self) -> String {
        format!(
            "-c lock_timeout={} -c idle_in_transaction_session_timeout={} -c statement_timeout={}",
            self.lock.as_millis(),
            self.idle_transaction.as_millis(),
            self.read.as_millis()
        )
    }
}
