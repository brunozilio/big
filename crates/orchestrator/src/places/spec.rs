use std::path::PathBuf;

use domain::Language;
use store::fence::Claim;
use store::{KeptRepository, WorkPlace};

#[derive(Debug, Clone)]
pub enum Make {
    Tree { repository: Option<PathBuf>, branch: String, base: Option<String>, expected: Option<String> },
    Scratch,
    Standing,
}

#[derive(Debug, Clone)]
pub struct Spec {
    pub name: String,
    pub path: PathBuf,
    pub owner: String,
    pub item: String,
    pub repository: Option<KeptRepository>,
    pub make: Make,
    pub language: Language,
    pub wait: std::time::Duration,
}

#[derive(Debug)]
pub struct Open {
    pub claim: Claim,
    pub row: WorkPlace,
    pub path: PathBuf,
    pub users: usize,
    pub brought: bool,
}
