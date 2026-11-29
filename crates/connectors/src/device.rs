use std::sync::{Arc, OnceLock};

use serde_json::Value;

pub trait ConnectorDevices: Send + Sync + std::fmt::Debug {
    fn call(&self, connection: &str, kind: &str, message: Value) -> Result<Value, String>;
}

static DEVICES: OnceLock<Arc<dyn ConnectorDevices>> = OnceLock::new();

pub fn install(devices: Arc<dyn ConnectorDevices>) {
    let _ = DEVICES.set(devices);
}

pub fn installed() -> Option<&'static Arc<dyn ConnectorDevices>> {
    DEVICES.get()
}
