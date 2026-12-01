#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Store(#[from] store::Error),
    #[error("there is no item {0}")]
    UnknownItem(String),
    #[error("the workflow could not be loaded: {0}")]
    Script(String),
    #[error("nothing in item {item} waits for a human at step {step}")]
    NotWaiting { item: String, step: String },
    #[error("the question of step {step} in item {item} no longer waits for an answer")]
    Late { item: String, step: String, kept: bool },
    #[error("there is no open question {0}")]
    UnknownAsk(String),
    #[error("the step {0} never started")]
    UnknownStep(String),
    #[error("the item {0} has ended")]
    Ended(String),
    #[error("no agent holds this lease token")]
    UnknownLeaseToken,
    #[error("{0}")]
    Content(String),
    #[error("{0}")]
    Branch(String),
    #[error("the lease could not answer: {0}")]
    Lease(String),
    #[error("the item {0} kept changing while it was being written")]
    Contended(String),
}

impl Error {
    pub fn lost(&self) -> bool {
        matches!(self, Self::Store(error) if error.lost())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
