use std::path::Path;

use domain::workflow::ItemId;
use domain::{AskId, Decision};
use futures_util::StreamExt;
use serde_json::{Value, json};
use server::{Answer, Told};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone)]
pub struct Remote {
    base: String,
    token: String,
    http: reqwest::Client,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Lent {
    Answered(Value),
    Refused(String),
    Unreachable,
}

async fn said(reply: reqwest::Response) -> Result<Value, String> {
    let status = reply.status();
    let body: Value = reply.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(body);
    }
    Err(body["error"].as_str().map_or_else(|| format!("the app answered {status}"), str::to_owned))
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
    pub fn at(url: &str, data: &Path) -> Result<Remote, String> {
        let file = data.join(server::CLI_TOKEN_FILE);
        let token = std::fs::read_to_string(&file).map_err(|_| {
            format!(
                "the {} running at {url} does not take commands from here yet (it keeps no {}); restart it with this version",
                brand::NAME,
                file.display()
            )
        })?;
        let http = reqwest::Client::builder().build().map_err(|error| error.to_string())?;
        Ok(Remote { base: url.trim_end_matches('/').to_owned(), token: token.trim().to_owned(), http })
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let url = format!("{}/api/cli/{path}", self.base);
        let sent = self.http.post(url).bearer_auth(&self.token).json(&body).send().await;
        said(sent.map_err(|error| error.to_string())?).await
    }

    pub async fn start(&self, workflow: &str, item: Value, model: Option<&str>) -> Result<ItemId, String> {
        let started = self.post("runs", json!({ "workflow": workflow, "item": item, "model": model })).await?;
        started["item"].as_str().map(ItemId::from).ok_or_else(|| "the app named no item".to_owned())
    }

    pub async fn follow(&self, id: &ItemId, sender: UnboundedSender<Told>) -> Result<(), String> {
        let url = format!("{}/api/cli/runs/{id}/events", self.base);
        let reply = self.http.get(url).bearer_auth(&self.token).send().await.map_err(|error| error.to_string())?;
        if !reply.status().is_success() {
            return said(reply).await.map(|_| ());
        }
        let mut body = reply.bytes_stream();
        let mut buffer = Vec::new();
        while let Some(chunk) = body.next().await {
            buffer.extend_from_slice(&chunk.map_err(|error| error.to_string())?);
            for told in events_of(&mut buffer) {
                if sender.send(told).is_err() {
                    return Ok(());
                }
            }
        }
        Ok(())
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

    pub async fn process(&self, provider: &str, call: &str, arguments: &Value) -> Lent {
        let url = format!("{}/api/cli/processes/{provider}/{call}", self.base);
        let Ok(reply) = self.http.post(url).bearer_auth(&self.token).json(arguments).send().await else {
            return Lent::Unreachable;
        };
        if matches!(reply.status().as_u16(), 401 | 404 | 405) {
            return Lent::Unreachable;
        }
        match said(reply).await {
            Ok(mut body) => Lent::Answered(body["answer"].take()),
            Err(reason) => Lent::Refused(reason),
        }
    }

    pub async fn hold(&self, port: u16) {
        let url = format!("{}/api/cli/held/{port}", self.base);
        let Ok(reply) = self.http.get(url).bearer_auth(&self.token).send().await else { return };
        let mut body = reply.bytes_stream();
        while let Some(Ok(_)) = body.next().await {}
    }

    pub async fn reload(&self) -> Result<Value, String> {
        self.post("reload", json!({})).await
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
