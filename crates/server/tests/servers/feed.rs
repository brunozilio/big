use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use serde_json::Value;

use crate::place::{Server, until};

#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub id: String,
    pub event: Value,
}

pub struct Feed {
    told: Arc<Mutex<Vec<Told>>>,
    reading: tokio::task::JoinHandle<()>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.reading.abort();
    }
}

fn blocks(buffer: &mut Vec<u8>, chunk: &[u8]) -> Vec<Told> {
    buffer.extend_from_slice(chunk);
    let mut found = Vec::new();
    while let Some(at) = buffer.windows(2).position(|pair| pair == b"\n\n") {
        let block: Vec<u8> = buffer.drain(..at + 2).collect();
        let block = String::from_utf8_lossy(&block);
        let line = |name: &str| block.lines().find_map(|line| line.strip_prefix(name)).map(str::trim).unwrap_or_default();
        if let Ok(event) = serde_json::from_str(line("data:")) {
            found.push(Told { id: line("id:").to_owned(), event });
        }
    }
    found
}

impl Feed {
    pub async fn of(server: &Server, after: &str) -> Feed {
        Feed::at(reqwest::Client::new().get(server.url(&format!("/api/live?after={after}")))).await
    }

    pub async fn at(request: reqwest::RequestBuilder) -> Feed {
        let answer = request.send().await.expect("the feed");
        assert_eq!(answer.status().as_u16(), 200);
        let told = Arc::new(Mutex::new(Vec::new()));
        let keeping = Arc::clone(&told);
        let reading = tokio::spawn(async move {
            let (mut body, mut buffer) = (answer.bytes_stream(), Vec::new());
            while let Some(Ok(chunk)) = body.next().await {
                let found = blocks(&mut buffer, &chunk);
                keeping.lock().expect("told").extend(found);
            }
        });
        Feed { told, reading }
    }

    pub fn told(&self) -> Vec<Told> {
        self.told.lock().expect("told").clone()
    }

    pub fn ended(&self) -> bool {
        self.reading.is_finished()
    }

    pub fn last(&self) -> String {
        self.told().iter().rev().find(|told| !told.id.is_empty()).map(|told| told.id.clone()).unwrap_or_default()
    }

    pub async fn until(&self, what: &str, check: impl Fn(&Value) -> bool) -> Value {
        let found = || self.told().into_iter().map(|told| told.event).find(|event| check(event));
        until(what, || async { found().is_some() }).await;
        found().expect("found")
    }
}

pub fn is(event: &Value, kind: &str) -> bool {
    event["type"] == kind
}
