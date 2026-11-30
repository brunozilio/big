use app::RunControl;

use super::stopwatch::Stopwatch;

#[derive(Default)]
pub struct Turn {
    pub run: Option<RunControl>,
    pub started: Option<Stopwatch>,
    pub queued: Vec<String>,
}

impl Turn {
    pub fn busy(&self) -> bool {
        self.run.is_some()
    }

    pub fn runs(&self, run: domain::RunId) -> bool {
        self.run.as_ref().is_some_and(|control| control.id() == run)
    }
}
