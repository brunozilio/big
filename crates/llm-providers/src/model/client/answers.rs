use std::sync::Arc;
use std::time::Duration;

use super::super::retry::{Attempt, Failed, with_retries};
use super::super::turn;
use super::super::{BoxFuture, CancellationToken, ModelApi, ModelError, OnDelta, Reply, TurnRequest};
use super::transport::Transport;

pub(super) struct Answers {
    transport: Arc<Transport>,
    backoff: Duration,
}

impl Answers {
    pub(super) fn new(transport: Arc<Transport>, backoff: Duration) -> Self {
        Self { transport, backoff }
    }
}

impl Attempt for Answers {
    fn once<'a>(
        &'a self,
        request: &'a TurnRequest,
        on: OnDelta<'a>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Reply, Failed>> {
        Box::pin(async move {
            let provider = self.transport.provider;
            let asked = turn::asked(provider, request);
            let opened = self.transport.open(&asked.turn, cancel).await?;
            turn::answer(provider, &asked, opened, on, cancel).await
        })
    }
}

impl ModelApi for Answers {
    fn turn<'a>(
        &'a self,
        request: &'a TurnRequest,
        on: OnDelta<'a>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Reply, ModelError>> {
        Box::pin(with_retries(self.transport.provider.name(), self.backoff, self, request, on, cancel))
    }
}
