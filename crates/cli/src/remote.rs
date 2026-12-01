use domain::workflow::ItemId;
use domain::{AskId, Decision};
use futures_util::StreamExt;
use serde_json::{Value, json};
use server::{Answer, OrchestratorEvent, Told};
use crate::servers::Api;
use tokio::sync::mpsc::UnboundedSender;

const MOST_MISSED: u32 = 5;
const AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

enum Heard {
    All,
    Cut { some: bool, why: String },
}

#[derive(Debug, Clone)]
pub struct Remote {
    api: Api,
}

pub fn events_of(buffer: &mut Vec<u8>) -> Vec<Told> {
    let mut found = Vec::new();
    while let Some(at) = buffer.windows(2).position(|pair| pair == b"\n\n") {
        let block: Vec<u8> = buffer.drain(..at + 2).collect();
        let block = String::from_utf8_lossy(&block);
        let data: String = block.lines().filter_map(|line| line.strip_prefix("data:")).map(str::trim_start).collect();
        if let Ok(told) = serde_json::from_str::<Told>(&data) {
            found.push(told);
        }
    }
    found
}

impl Remote {
    pub fn of(api: Api) -> Remote {
        Remote { api }
    }

    pub fn base(&self) -> &str {
        &self.api.base
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        Ok(self.api.post(&format!("/api/cli/{path}"), &body).await?)
    }

    pub async fn start(&self, workflow: &str, item: Value, model: Option<&str>) -> Result<ItemId, String> {
        let started = self.post("runs", json!({ "workflow": workflow, "item": item, "model": model })).await?;
        started["item"].as_str().map(ItemId::from).ok_or_else(|| "the app named no item".to_owned())
    }

    pub async fn follow(&self, id: &ItemId, sender: UnboundedSender<Told>) -> Result<(), String> {
        let mut missed = 0;
        loop {
            let cut = match self.heard(id, &sender).await {
                Heard::All => return Ok(()),
                Heard::Cut { some, why } => {
                    missed = if some { 1 } else { missed + 1 };
                    why
                }
            };
            if missed > MOST_MISSED {
                return Err(cut);
            }
            tracing::debug!(cut, missed, "the item's events are asked for again");
            tokio::time::sleep(AGAIN * missed).await;
        }
    }

    async fn heard(&self, id: &ItemId, sender: &UnboundedSender<Told>) -> Heard {
        let mut some = false;
        let reply = match self.api.stream(&format!("/api/cli/runs/{id}/events")).await {
            Ok(reply) => reply,
            Err(refused) => return Heard::Cut { some, why: refused.message },
        };
        let mut body = reply.bytes_stream();
        let mut buffer = Vec::new();
        while let Some(chunk) = body.next().await {
            match chunk {
                Ok(chunk) => buffer.extend_from_slice(&chunk),
                Err(error) => return Heard::Cut { some, why: error.to_string() },
            }
            for told in events_of(&mut buffer) {
                some = true;
                let last = matches!(told, Told::Kernel { event: OrchestratorEvent::ItemEnded { .. } });
                if sender.send(told).is_err() || last {
                    return Heard::All;
                }
            }
        }
        Heard::Cut { some, why: "the server stopped telling before the item ended".to_owned() }
    }

    pub async fn answer(&self, ask: &AskId, decision: &Decision) -> Result<(), String> {
        let body = serde_json::to_value(decision).map_err(|error| error.to_string())?;
        self.post(&format!("asks/{}", ask.0), body).await.map(|_| ())
    }

    pub async fn human(&self, id: &ItemId, answer: &Answer<'_>) -> Result<(), String> {
        let body = json!({ "action": answer.action, "payload": answer.payload, "asked": answer.asked });
        self.post(&format!("runs/{id}/steps/{}", answer.step), body).await.map(|_| ())
    }

    pub async fn cancel(&self, id: &ItemId) -> Result<(), String> {
        self.post(&format!("runs/{id}/cancel"), json!({})).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_events_are_read_and_a_cut_one_waits_for_the_rest() {
        let named = domain::workflow::WorkItem { name: Some("ação".into()), ..Default::default() };
        let item = Told::Item { item: Box::new(named) };
        let line = serde_json::to_string(&item).expect("json");
        let middle = line.find('ç').expect("accent") + 1;
        let (first, rest) = line.as_bytes().split_at(middle);
        let mut buffer = format!(": keep-alive\n\ndata: {line}\n\ndata: ").into_bytes();
        buffer.extend_from_slice(first);
        assert_eq!(events_of(&mut buffer), std::slice::from_ref(&item));
        buffer.extend_from_slice(rest);
        buffer.extend_from_slice(b"\n\n");
        assert_eq!(events_of(&mut buffer), [item]);
        assert!(buffer.is_empty());
    }
}
