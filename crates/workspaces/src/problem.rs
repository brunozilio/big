use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Problem {
    #[error("the folder has {bytes} bytes to keep and the limit is {most}")]
    TooBig { bytes: u64, most: u64 },
    #[error("the folder has {files} files to keep and the limit is {most}")]
    TooMany { files: usize, most: usize },
    #[error("{0}")]
    Refused(String),
    #[error("what was saved needs {0}, and the repository no longer has it")]
    Missing(String),
    #[error("git {asked}: {said}")]
    Git { asked: String, said: String },
    #[error("git {0} took too long")]
    TookLong(String),
    #[error("{0}")]
    Io(#[from] io::Error),
}

pub type Result<T> = std::result::Result<T, Problem>;

impl Problem {
    pub fn lasting(&self) -> bool {
        matches!(self, Problem::TooBig { .. } | Problem::TooMany { .. } | Problem::Refused(_))
    }
}
