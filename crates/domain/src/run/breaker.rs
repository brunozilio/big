use std::collections::BTreeMap;

const FAILS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trip {
    Transient,
    Permanent,
}

#[derive(Debug, Default)]
pub struct Breaker {
    fails: BTreeMap<String, u32>,
    open_until: BTreeMap<String, u64>,
}

impl Breaker {
    pub fn open(&self, key: &str, now_ms: u64) -> bool {
        self.open_until.get(key).is_some_and(|until| *until > now_ms)
    }

    pub fn allow(&self, key: &str, now_ms: u64) -> bool {
        !self.open(key, now_ms)
    }

    pub fn success(&mut self, key: &str) {
        self.fails.remove(key);
        self.open_until.remove(key);
    }

    pub fn fail(&mut self, key: &str, now_ms: u64, trip: Trip, cooldown_ms: u64) -> bool {
        match trip {
            Trip::Permanent => {
                self.fails.remove(key);
                self.open_until.insert(key.to_owned(), now_ms.saturating_add(cooldown_ms));
                return true;
            }
            Trip::Transient => {
                let count = self.fails.entry(key.to_owned()).or_default();
                *count += 1;
                if *count >= FAILS {
                    self.fails.remove(key);
                    self.open_until.insert(key.to_owned(), now_ms.saturating_add(cooldown_ms));
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_transient_failures_open_the_circuit_until_cooldown() {
        let mut breaker = Breaker::default();
        let key = "k";
        assert!(breaker.allow(key, 0));
        assert!(!breaker.fail(key, 0, Trip::Transient, 100));
        assert!(!breaker.fail(key, 0, Trip::Transient, 100));
        assert!(breaker.fail(key, 0, Trip::Transient, 100));
        assert!(!breaker.allow(key, 50));
        assert!(breaker.allow(key, 200));
    }

    #[test]
    fn a_permanent_failure_opens_immediately() {
        let mut breaker = Breaker::default();
        assert!(breaker.fail("x", 10, Trip::Permanent, 50));
        assert!(!breaker.allow("x", 20));
        assert!(breaker.allow("x", 61));
    }

    #[test]
    fn success_closes_an_open_circuit() {
        let mut breaker = Breaker::default();
        breaker.fail("k", 0, Trip::Permanent, 1000);
        assert!(!breaker.allow("k", 1));
        breaker.success("k");
        assert!(breaker.allow("k", 1));
    }
}
