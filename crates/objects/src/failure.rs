use thiserror::Error;

pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Failure {
    #[error("there is no such object")]
    Missing,
    #[error("the object already exists")]
    Exists,
    #[error("the storage refused the access: {0}")]
    Auth(String),
    #[error("the storage could not answer: {0}")]
    Transient(String),
    #[error("{0}")]
    Permanent(String),
}

impl Failure {
    pub fn permanent(message: impl std::fmt::Display) -> Failure {
        Failure::Permanent(message.to_string())
    }

    pub fn transient(message: impl std::fmt::Display) -> Failure {
        Failure::Transient(message.to_string())
    }

    pub fn of_status(status: u16, message: &str) -> Failure {
        let said = format!("it answered {status}: {message}");
        match status {
            404 | 410 => Failure::Missing,
            401 | 403 => Failure::Auth(said),
            408 | 409 | 425 | 429 => Failure::Transient(said),
            412 => Failure::Exists,
            status if status >= 500 => Failure::Transient(said),
            _ => Failure::Permanent(said),
        }
    }

    pub fn named(kind: &str, message: String) -> Option<Failure> {
        Some(match kind {
            "missing" => Failure::Missing,
            "exists" => Failure::Exists,
            "auth" => Failure::Auth(message),
            "transient" => Failure::Transient(message),
            "permanent" => Failure::Permanent(message),
            _ => return None,
        })
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Failure {
        match error.kind() {
            std::io::ErrorKind::NotFound => Failure::Missing,
            std::io::ErrorKind::AlreadyExists => Failure::Exists,
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted => Failure::transient(error),
            _ => Failure::permanent(error),
        }
    }
}
