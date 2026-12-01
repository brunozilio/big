use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::{Failure, Result};

const AHEAD: usize = 4;

pub struct Body {
    chunks: mpsc::Receiver<Result<Bytes>>,
}

impl std::fmt::Debug for Body {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Body")
    }
}

impl Body {
    pub(crate) fn channel() -> (mpsc::Sender<Result<Bytes>>, Body) {
        let (sender, chunks) = mpsc::channel(AHEAD);
        (sender, Body { chunks })
    }

    pub async fn next(&mut self) -> Option<Result<Bytes>> {
        self.chunks.recv().await
    }

    pub async fn collected(mut self, most: u64) -> Result<Vec<u8>> {
        let mut all = Vec::new();
        while let Some(chunk) = self.next().await {
            let chunk = chunk?;
            if all.len() as u64 + chunk.len() as u64 > most {
                return Err(Failure::Permanent(format!("the object is over {most} bytes")));
            }
            all.extend_from_slice(&chunk);
        }
        Ok(all)
    }

    pub fn into_stream(self) -> impl Stream<Item = Result<Bytes>> + Send + 'static {
        futures_util::stream::unfold(self, |mut body| async move { body.next().await.map(|chunk| (chunk, body)) }).fuse()
    }
}

#[derive(Debug)]
pub(crate) struct Checked {
    expected: Option<String>,
    size: u64,
    seen: u64,
    digest: Sha256,
}

impl Checked {
    pub(crate) fn new(expected: Option<String>, size: u64) -> Checked {
        Checked { expected, size, seen: 0, digest: Sha256::new() }
    }

    pub(crate) fn seen(&self) -> u64 {
        self.seen
    }

    pub(crate) fn take(&mut self, chunk: &[u8]) {
        self.seen += chunk.len() as u64;
        if self.expected.is_some() {
            self.digest.update(chunk);
        }
    }

    pub(crate) fn whole(self) -> Result<()> {
        if self.seen != self.size {
            return Err(Failure::Permanent(format!("the object has {} bytes instead of {}", self.seen, self.size)));
        }
        match self.expected {
            Some(expected) if expected != hex(&self.digest.finalize()) => {
                Err(Failure::Permanent("the object is not what was kept: its sha256 differs".into()))
            }
            _ => Ok(()),
        }
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
