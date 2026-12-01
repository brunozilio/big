use std::sync::Arc;

use serde_json::Value;

pub trait Elsewhere: Send + Sync {
    fn folder(&self) -> &str;

    fn run(&self, tool: &str, input: &Value, stop: &std::sync::atomic::AtomicBool) -> Value;
}

#[derive(Clone)]
pub struct Computer(pub Arc<dyn Elsewhere>);

impl PartialEq for Computer {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Computer {}

impl std::fmt::Debug for Computer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Computer").field(&self.0.folder()).finish()
    }
}
