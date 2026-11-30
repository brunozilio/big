use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use tokio::runtime::Runtime;

use crate::remote::{Lent, Remote};

struct App {
    remote: Remote,
    runtime: Runtime,
    ports: Mutex<HashSet<u16>>,
}

struct Held(tokio::task::AbortHandle);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl App {
    fn ask(self: &Arc<Self>, provider: &str, call: &str, arguments: &Value) -> Lent {
        let (remote, provider, call, arguments) =
            (self.remote.clone(), provider.to_owned(), call.to_owned(), arguments.clone());
        let (sender, receiver) = std::sync::mpsc::channel();
        self.runtime.spawn(async move {
            let _ = sender.send(remote.process(&provider, &call, &arguments).await);
        });
        receiver.recv().unwrap_or(Lent::Unreachable)
    }

    fn ports(&self) -> std::sync::MutexGuard<'_, HashSet<u16>> {
        self.ports.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Borrowing(Arc<App>);

impl app::Lender for Borrowing {
    fn call(&self, provider: &str, name: &str, arguments: &Value) -> Option<Result<Value, String>> {
        match self.0.ask(provider, name, arguments) {
            Lent::Unreachable => None,
            Lent::Refused(reason) => Some(Err(reason)),
            Lent::Answered(answer) => {
                let port = answer["port"].as_u64().and_then(|port| u16::try_from(port).ok());
                self.0.ports().extend(port);
                Some(Ok(answer))
            }
        }
    }

    fn hold(&self, port: u16) -> Option<app::Hold> {
        if !self.0.ports().contains(&port) {
            return None;
        }
        let remote = self.0.remote.clone();
        let task = self.0.runtime.spawn(async move { remote.hold(port).await });
        Some(Box::new(Held(task.abort_handle())))
    }
}

pub fn from_the_open_app(data: &Path) {
    let Some(url) = crate::instance::address(data) else { return };
    let remote = match Remote::at(&url, data) {
        Ok(remote) => remote,
        Err(error) => return tracing::debug!(error, "the models on this computer are not shared with the open app"),
    };
    let built = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build();
    match built {
        Ok(runtime) => {
            let app = App { remote, runtime, ports: Mutex::default() };
            app::borrow_processes_from(Box::new(Borrowing(Arc::new(app))));
        }
        Err(error) => tracing::warn!(%error, "the models on this computer are not shared with the open app"),
    }
}
