mod cleanup;
mod invoked;
mod limit;
mod repeats;
mod rules;
mod savings;

pub use cleanup::clean;
pub use limit::{CUT_NOTE, DEFAULT_LIMIT, LARGEST_LIMIT, OutputLimit, SMALLEST_LIMIT};
pub use rules::{EXPORT, FILE, Filtered, Rules};
pub use savings::{Saving, report};

use brand::features as flags;

use crate::features::on;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shaping {
    pub cleanup: bool,
    pub filters: bool,
    pub savings: bool,
}

impl Shaping {
    pub fn configured() -> Self {
        Self {
            cleanup: on(flags::OUTPUT_CLEANUP.get()),
            filters: on(flags::OUTPUT_FILTERS.get()),
            savings: on(flags::OUTPUT_SAVINGS.get()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_follows_its_own_flag_in_the_config() {
        assert_eq!(Shaping::default(), Shaping { cleanup: false, filters: false, savings: false });
        let configured = Shaping::configured();
        assert_eq!(configured.cleanup, on(flags::OUTPUT_CLEANUP.get()));
        assert_eq!(configured.filters, on(flags::OUTPUT_FILTERS.get()));
        assert_eq!(configured.savings, on(flags::OUTPUT_SAVINGS.get()));
    }
}
