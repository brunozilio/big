use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::body::{Body, Checked, hex};
use crate::sending::{Outcome, Replied, Wire, lost, meta_of, text_of};
use crate::storage::{Got, Meta, Put, Source, runtime};
use crate::{Asked, Describe, Failure, Key, Operation, Page, Result, Span};

const MOST_LISTED: usize = 16 * 1024 * 1024;
const LONGEST_PAUSE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct Remote {
    describe: Arc<dyn Describe>,
    wire: Wire,
    place: String,
    prefix: String,
    attempts: u32,
    pause: Duration,
}

struct Attempts {
    left: u32,
    pause: Duration,
    refused: bool,
}

impl Attempts {
    async fn again(&mut self, failure: &Failure, asked_to_wait: Option<Duration>) -> bool {
        self.left = self.left.saturating_sub(1);
        let worth = match failure {
            Failure::Transient(_) => true,
            Failure::Auth(_) => !std::mem::replace(&mut self.refused, true),
            _ => false,
        };
        if !worth || self.left == 0 {
            return false;
        }
        let mut random = [0_u8; 1];
        let _ = getrandom::fill(&mut random);
        let jittered = self.pause.mul_f64(0.5 + f64::from(random[0]) / 512.0);
        tokio::time::sleep(asked_to_wait.unwrap_or(jittered)).await;
        self.pause = (self.pause * 2).min(LONGEST_PAUSE);
        true
    }
}

impl Remote {
    pub fn new(
        describe: Arc<dyn Describe>,
        place: &str,
        prefix: &str,
        network: &platform::network::Settings,
        blocked: &str,
        agent: &str,
    ) -> Result<Remote> {
        let prefix = prefix.trim().trim_matches('/');
        let prefix = if prefix.is_empty() { String::new() } else { format!("{prefix}/") };
        let wire = Wire::new(network, blocked, agent, Duration::from_secs(60))?;
        let (attempts, pause) = (5, Duration::from_millis(200));
        Ok(Remote { describe, wire, place: place.to_owned(), prefix, attempts, pause })
    }

    #[must_use]
    pub fn retrying(mut self, attempts: u32, pause: Duration) -> Remote {
        (self.attempts, self.pause) = (attempts.max(1), pause);
        self
    }

    #[must_use]
    pub fn stalling_after(mut self, stall: Duration) -> Remote {
        self.wire.stall = stall;
        self
    }

    pub(crate) fn identity(&self) -> String {
        format!("{}\n{}", self.place, self.prefix)
    }

    fn asked(&self, operation: Operation, key: &str) -> Asked {
        Asked::new(operation, &self.place, format!("{}{key}", self.prefix))
    }

    fn attempts(&self) -> Attempts {
        Attempts { left: self.attempts, pause: self.pause, refused: false }
    }

    async fn once(
        &self,
        asked: &Asked,
        source: Option<&Source>,
    ) -> std::result::Result<Replied, (Failure, Option<Duration>)> {
        let request = self.describe.request(asked).await.map_err(|failure| (failure, None))?;
        match self.wire.send(asked, request, source).await.map_err(|failure| (failure, None))? {
            Outcome::Done(replied) => Ok(replied),
            Outcome::Refused(status, said, wait) => Err((self.describe.failed(asked, status, &said).await, wait)),
        }
    }

    async fn sent(&self, asked: &Asked, source: Option<&Source>) -> Result<Option<Replied>> {
        let mut attempts = self.attempts();
        let mut repeated = false;
        let mut asked = asked.clone();
        loop {
            let (failure, wait) = match self.once(&asked, source).await {
                Ok(replied) => return Ok(Some(replied)),
                Err(failed) => failed,
            };
            if repeated && failure == Failure::Exists && self.is_ours(&asked).await {
                return Ok(None);
            }
            if !attempts.again(&failure, wait).await {
                return Err(failure);
            }
            repeated = true;
            asked.renewed = matches!(failure, Failure::Auth(_));
            tracing::warn!(operation = ?asked.operation, error = %failure, "the storage is being asked again");
        }
    }

    async fn answered(&self, asked: &Asked) -> Result<Replied> {
        self.sent(asked, None).await?.ok_or(Failure::Exists)
    }

    async fn is_ours(&self, asked: &Asked) -> bool {
        let head = Asked { operation: Operation::Head, absent: false, ..asked.clone() };
        let found = self.once(&head, None).await.ok().and_then(|replied| meta_of(&replied).ok());
        found.is_some_and(|meta| meta.sha256.as_deref() == Some(asked.sha256.as_str()))
    }

    pub(crate) async fn put(&self, key: &Key, source: Source, put: Put) -> Result<Meta> {
        let (size, sha256) = match &source {
            Source::Bytes(bytes) => (bytes.len() as u64, hex(&Sha256::digest(bytes))),
            Source::Spooled(spooled) => (spooled.size(), spooled.sha256().to_owned()),
        };
        let mut asked = self.asked(Operation::Put, key.as_str());
        asked.size = size;
        asked.sha256.clone_from(&sha256);
        asked.content_type.clone_from(&put.content_type);
        asked.absent = put.absent;
        self.sent(&asked, Some(&source)).await?;
        Ok(Meta { size, content_type: put.content_type, sha256: Some(sha256), modified: 0 })
    }

    pub(crate) async fn head(&self, key: &Key) -> Result<Meta> {
        let replied = self.answered(&self.asked(Operation::Head, key.as_str())).await?;
        meta_of(&replied)
    }

    pub(crate) async fn get(&self, key: &Key, span: Option<Span>) -> Result<Got> {
        let mut asked = self.asked(Operation::Get, key.as_str());
        asked.range = span;
        let replied = self.answered(&asked).await?;
        let meta = meta_of(&replied)?;
        let (start, size) = match span {
            Some(_) if replied.response.status().as_u16() != 206 => {
                return Err(Failure::permanent("the storage ignored the range"));
            }
            Some(span) => (span.start, span.end.saturating_sub(span.start) + 1),
            None => (0, meta.size),
        };
        let (sender, body) = Body::channel();
        let streaming = Streaming {
            remote: self.clone(),
            asked,
            start,
            checked: Checked::new(meta.sha256.clone().filter(|_| span.is_none()), size),
            size,
            sha256: meta.sha256.clone(),
        };
        runtime().spawn(streaming.run(replied.response, sender));
        Ok(Got { meta, span, body })
    }

    pub(crate) async fn delete(&self, key: &Key) -> Result<bool> {
        match self.answered(&self.asked(Operation::Delete, key.as_str())).await {
            Ok(_) => Ok(true),
            Err(Failure::Missing) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn list(&self, prefix: &str, cursor: Option<&str>, limit: u32) -> Result<Page> {
        let mut asked = self.asked(Operation::List, prefix);
        asked.cursor = cursor.map(str::to_owned);
        asked.limit = limit.clamp(1, 1000);
        let replied = self.answered(&asked).await?;
        let text = text_of(replied.response, MOST_LISTED, self.wire.stall).await?;
        let mut page = self.describe.listed(&asked, &text).await?;
        page.objects.retain_mut(|listed| match listed.key.strip_prefix(&self.prefix) {
            Some(own) if Key::new(own).is_ok() => {
                listed.key = own.to_owned();
                true
            }
            _ => false,
        });
        Ok(page)
    }
}

struct Streaming {
    remote: Remote,
    asked: Asked,
    start: u64,
    size: u64,
    sha256: Option<String>,
    checked: Checked,
}

impl Streaming {
    async fn run(mut self, mut response: reqwest::Response, sender: mpsc::Sender<Result<Bytes>>) {
        let mut attempts = self.remote.attempts();
        loop {
            let failure = match self.drained(response, &sender).await {
                Ok(true) => {
                    if let Err(error) = self.checked.whole() {
                        let _ = sender.send(Err(error)).await;
                    }
                    return;
                }
                Ok(false) => return,
                Err(failure) => failure,
            };
            let again = attempts.again(&failure, None).await;
            response = match if again { self.resumed().await } else { Err(failure) } {
                Ok(next) => next,
                Err(error) => {
                    let _ = sender.send(Err(error)).await;
                    return;
                }
            };
        }
    }

    async fn drained(&mut self, mut response: reqwest::Response, sender: &mpsc::Sender<Result<Bytes>>) -> Result<bool> {
        while self.checked.seen() < self.size {
            let next = tokio::time::timeout(self.remote.wire.stall, response.chunk()).await;
            let next = next.map_err(|_| Failure::transient("the storage stopped sending"))?;
            let Some(chunk) = next.map_err(|error| lost(&error))? else {
                return Err(Failure::transient("the storage stopped halfway"));
            };
            let left = self.size - self.checked.seen();
            if chunk.len() as u64 > left {
                return Err(Failure::permanent("the storage sent more than the object has"));
            }
            self.checked.take(&chunk);
            if sender.send(Ok(chunk)).await.is_err() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn resumed(&self) -> Result<reqwest::Response> {
        let mut asked = self.asked.clone();
        let at = self.start + self.checked.seen();
        asked.range = Some(Span { start: at, end: self.start + self.size.saturating_sub(1) });
        let replied = self.remote.answered(&asked).await?;
        let meta = meta_of(&replied)?;
        if replied.response.status().as_u16() != 206 || meta.sha256 != self.sha256 {
            return Err(Failure::permanent("the object changed while it was being read"));
        }
        Ok(replied.response)
    }
}
