use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use domain::workflow::ItemId;
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream, Stream};
use serde_json::{Value, json};

use crate::cli::{Told, spoken_here};
use crate::peers::{At, RUN};
use crate::state::Ctx;

pub const LAST_WORDS: Duration = Duration::from_millis(500);
const LOOKED_EVERY: Duration = Duration::from_millis(500);

struct Following {
    ctx: Ctx,
    id: ItemId,
    at: At,
    told: BoxStream<'static, Told>,
}

async fn place(ctx: &Ctx, id: &ItemId) -> At {
    let (shared, id) = (Arc::clone(ctx), id.clone());
    let looked = tokio::task::spawn_blocking(move || {
        shared.backend.peers.together().map(|together| together.item(&id))
    });
    match looked.await {
        Ok(Some(Ok(at))) => at,
        _ => At::Nobody,
    }
}

fn read(buffer: &mut Vec<u8>, chunk: &[u8]) -> Vec<Told> {
    buffer.extend_from_slice(chunk);
    let mut found = Vec::new();
    while let Some(at) = buffer.windows(2).position(|pair| pair == b"\n\n") {
        let block: Vec<u8> = buffer.drain(..at + 2).collect();
        let block = String::from_utf8_lossy(&block);
        let data: String = block.lines().filter_map(|line| line.strip_prefix("data:")).map(str::trim_start).collect();
        found.extend(serde_json::from_str::<Told>(&data));
    }
    found
}

async fn from(ctx: &Ctx, id: &ItemId, server: &str) -> BoxStream<'static, Told> {
    let Some(together) = ctx.backend.peers.together() else { return stream::empty().boxed() };
    match together.streamed(server, RUN, &json!({ "item": id.as_str() })).await {
        Ok(answer) => {
            let mut buffer = Vec::new();
            let chunks = answer.bytes_stream().take_while(|chunk| std::future::ready(chunk.is_ok()));
            let told = chunks.map(move |chunk| read(&mut buffer, &chunk.unwrap_or_default()));
            told.flat_map(stream::iter).boxed()
        }
        Err(away) => {
            tracing::debug!(?away, server, item = %id, "what the agent of this item says is not heard now");
            stream::empty().boxed()
        }
    }
}

async fn heard_at(ctx: &Ctx, id: &ItemId, at: &At) -> BoxStream<'static, Told> {
    match at {
        At::Here => spoken_here(ctx, id).boxed(),
        At::There(server) => from(ctx, id, server).await,
        At::Nobody => stream::empty().boxed(),
    }
}

impl Following {
    async fn next(&mut self) -> Option<Told> {
        loop {
            match tokio::time::timeout(LOOKED_EVERY, self.told.next()).await {
                Ok(Some(told)) => return Some(told),
                Ok(None) => tokio::time::sleep(LOOKED_EVERY).await,
                Err(_) if place(&self.ctx, &self.id).await == self.at => continue,
                Err(_) => {}
            }
            self.at = place(&self.ctx, &self.id).await;
            self.told = heard_at(&self.ctx, &self.id, &self.at).await;
        }
    }
}

pub fn engine(ctx: &Ctx, id: &ItemId) -> impl Stream<Item = Told> + use<> {
    let (ctx, id) = (Arc::clone(ctx), id.clone());
    stream::once(async move {
        let at = place(&ctx, &id).await;
        let told = heard_at(&ctx, &id, &at).await;
        let following = Following { ctx, id, at, told };
        stream::unfold(following, |mut following| async move { following.next().await.map(|told| (told, following)) })
    })
    .flatten()
}

pub async fn run(State(ctx): State<Ctx>, Json(body): Json<Value>) -> Response {
    let id = ItemId::from(body["item"].as_str().unwrap_or_default());
    let sent = spoken_here(&ctx, &id).filter_map(|told| async move {
        serde_json::to_string(&told).ok().map(|data| Ok::<Event, Infallible>(Event::default().data(data)))
    });
    ctx.drain.ending(Sse::new(sent).keep_alive(KeepAlive::default()).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_another_server_tells_is_read_even_when_cut_anywhere() {
        let told = Told::Engine { run: domain::RunId::new(), event: domain::EngineEvent::TextDelta("ação".into()) };
        let line = format!("data: {}\n\n", serde_json::to_string(&told).expect("json"));
        for cut in 0..line.len() {
            let (first, rest) = line.as_bytes().split_at(cut);
            let mut buffer = b": keep-alive\n\n".to_vec();
            let mut found = read(&mut buffer, first);
            found.extend(read(&mut buffer, rest));
            assert_eq!(found, std::slice::from_ref(&told), "{cut}");
        }
    }
}
