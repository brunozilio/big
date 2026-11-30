use std::any::Any;
use std::sync::OnceLock;

use serde_json::Value;

pub type Hold = Box<dyn Any + Send>;

pub trait Lender: Send + Sync {
    fn call(&self, provider: &str, name: &str, arguments: &Value) -> Option<Result<Value, String>>;

    fn hold(&self, port: u16) -> Option<Hold>;
}

static LENDER: OnceLock<Box<dyn Lender>> = OnceLock::new();

pub fn borrow_from(lender: Box<dyn Lender>) {
    if LENDER.set(lender).is_err() {
        tracing::debug!("the providers already borrow their processes from somewhere");
    }
}

pub(super) fn call(provider: &str, name: &str, arguments: &Value) -> Option<Result<Value, String>> {
    LENDER.get()?.call(provider, name, arguments)
}

pub fn held_here(port: u16) -> Option<Hold> {
    processes::lease_url(&format!("http://127.0.0.1:{port}")).map(|lease| Box::new(lease) as Hold)
}

pub(crate) fn held(url: &str) -> Option<Hold> {
    if let Some(lease) = processes::lease_url(url) {
        return Some(Box::new(lease));
    }
    let lender = LENDER.get()?;
    lender.hold(url::Url::parse(url).ok()?.port()?)
}
