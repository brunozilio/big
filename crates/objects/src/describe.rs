use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    Put,
    Get,
    Head,
    Delete,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: u64,
    pub end: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    pub operation: Operation,
    pub place: String,
    pub key: String,
    pub size: u64,
    pub sha256: String,
    pub content_type: String,
    pub absent: bool,
    pub range: Option<Span>,
    pub cursor: Option<String>,
    pub limit: u32,
    pub renewed: bool,
}

impl Asked {
    pub fn new(operation: Operation, place: &str, key: String) -> Asked {
        Asked {
            operation,
            place: place.to_owned(),
            key,
            size: 0,
            sha256: String::new(),
            content_type: String::new(),
            absent: false,
            range: None,
            cursor: None,
            limit: 0,
            renewed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub sha256_header: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Listed {
    pub key: String,
    pub size: u64,
    #[serde(default)]
    pub modified: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Page {
    #[serde(default)]
    pub objects: Vec<Listed>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[async_trait]
pub trait Describe: Send + Sync + std::fmt::Debug {
    async fn request(&self, asked: &Asked) -> Result<Request>;

    async fn listed(&self, asked: &Asked, body: &str) -> Result<Page>;

    async fn failed(&self, asked: &Asked, status: u16, body: &str) -> crate::Failure;
}
