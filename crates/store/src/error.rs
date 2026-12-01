#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Database(#[from] database::Error),
    #[error("stored json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("number out of range: {0}")]
    OutOfRange(String),
    #[error("another server took over {0}")]
    Lost(String),
    #[error("the item {member} already belongs to {item}")]
    Linked { member: String, item: String },
}

impl Error {
    pub fn busy(&self) -> bool {
        matches!(self, Self::Database(error) if error.busy())
    }

    pub fn unreadable(&self) -> bool {
        matches!(self, Self::Json(_) | Self::OutOfRange(_))
    }

    pub fn lost(&self) -> bool {
        matches!(self, Self::Lost(_))
    }

    pub fn conflict(&self) -> bool {
        matches!(self, Self::Database(error) if error.conflict())
    }
}
