use std::sync::{Arc, Mutex, PoisonError};

use app::ConnectorAsk;
use app::policy_gate::Asked;
use connectors::Connectors;
use domain::mcp::{LocalMcp, McpEndpoint, respond, text_result};
use domain::permission::Surface;
use domain::redact::Known;
use orchestrator::mcp_resources::{Resource, Serve};
use serde_json::{Value, json};
use store::{ConnectionRecord, Store};

use super::connector::{self, Tool, Wanted};
use super::connector_flow;
use crate::calls::connection;

const STAGE: &str = "tools/call";

struct Listed {
    records: Vec<ConnectionRecord>,
    tools: Arc<Vec<Tool>>,
}

struct RunConnectors {
    store: Arc<Store>,
    hub: Arc<Connectors>,
    runtime: tokio::runtime::Handle,
    declared: Vec<Resource>,
    owner: String,
    ask: ConnectorAsk,
    known: Known,
    listed: Mutex<Option<Listed>>,
}

fn unchanged(left: &[ConnectionRecord], right: &[ConnectionRecord]) -> bool {
    let key = |record: &ConnectionRecord| (record.id.clone(), record.label.clone(), record.capabilities.clone());
    left.len() == right.len() && left.iter().zip(right).all(|(left, right)| key(left) == key(right))
}

impl RunConnectors {
    fn records(&self) -> Option<Vec<ConnectionRecord>> {
        let found = self.store.connections_of(&self.owner);
        found.inspect_err(|error| tracing::warn!(%error, "the connections of a run could not be read")).ok()
    }

    fn fresh(&self, records: &[ConnectionRecord]) -> Vec<Tool> {
        let methods = connector::methods_of(&self.hub, records, &self.runtime);
        let mut tools: Vec<Tool> = Vec::new();
        for serve in self.declared.iter().flat_map(|resource| &resource.serves) {
            let Serve::Connector { connector, actions, writes } = serve else { continue };
            let wanted = Wanted { provider: connector, actions, writes: *writes, connection: None };
            for tool in connector::tools_of(&self.hub, records.to_vec(), &methods, &wanted) {
                if !tools.iter().any(|known| known.definition["name"] == tool.definition["name"]) {
                    tools.push(tool);
                }
            }
        }
        tools
    }

    fn tools(&self) -> Arc<Vec<Tool>> {
        let mut listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(records) = self.records() else {
            return listed.as_ref().map(|known| Arc::clone(&known.tools)).unwrap_or_default();
        };
        if let Some(known) = listed.as_mut().filter(|known| unchanged(&known.records, &records)) {
            return Arc::clone(&known.tools);
        }
        let tools = Arc::new(self.fresh(&records));
        *listed = Some(Listed { records, tools: Arc::clone(&tools) });
        tools
    }

    fn call(&self, tool: &Tool, arguments: &Value) -> Value {
        let arguments = if arguments.is_null() { json!({}) } else { arguments.clone() };
        let (name, levels) = (connector::served(tool), app::labels::levels());
        let asked = Asked { surface: Surface::Chat, stage: STAGE, owner: &self.owner, operation: Some(&tool.action) };
        if let Some(told) = connector_flow::refused(asked, &name, &tool.spec, &levels, &self.ask.reads.held()) {
            return text_result(told, true);
        }
        let Ok(key) = crate::attachments::random_id() else {
            return text_result("No idempotency key could be made.", true);
        };
        let key = format!("{}:{key}", brand::connectors::MARKER.get());
        let Some(record) = self.records().and_then(|all| all.into_iter().find(|found| found.id == tool.record.id))
        else {
            return text_result("This connection is no longer available.", true);
        };
        let (reached, charged) = (connection(&record), domain::origin::Attribution::default());
        let called = async {
            let value =
                self.hub.call_for(Some(&charged), &reached, &record.settings, &tool.action, &arguments, &key).await?;
            Ok::<_, connectors::ActionError>(self.hub.labelled(&reached, &tool.action, value, &self.known).await)
        };
        let answered = std::thread::scope(|scope| scope.spawn(|| self.runtime.block_on(called)).join());
        match answered {
            Ok(Ok(mut labelled)) => {
                let mut images = Vec::new();
                pictured(&mut labelled.value, &mut images);
                let (read, text) = connector_flow::shown(&levels, labelled);
                self.ask.reads.keep(read);
                let content: Vec<Value> =
                    std::iter::once(json!({ "type": "text", "text": text })).chain(images).collect();
                json!({ "content": content, "isError": false })
            }
            Ok(Err(error)) => text_result(error.message, true),
            Err(_) => text_result("The call failed.", true),
        }
    }
}

fn pictured(value: &mut Value, images: &mut Vec<Value>) {
    let image = match (value["media_type"].as_str(), value["data"].as_str()) {
        (Some(mime), Some(data)) if domain::Image::from_mcp(mime, data).is_ok() => {
            Some(json!({ "type": "image", "mimeType": mime, "data": data }))
        }
        _ => None,
    };
    if let Some(image) = image {
        images.push(image);
        *value = json!("attached as an image");
        return;
    }
    match value {
        Value::Array(all) => all.iter_mut().for_each(|one| pictured(one, images)),
        Value::Object(fields) => fields.values_mut().for_each(|one| pictured(one, images)),
        _ => {}
    }
}

impl McpEndpoint for RunConnectors {
    fn handle(&self, message: &Value) -> Option<Value> {
        let described = super::resources::described(&self.declared.iter().collect::<Vec<_>>());
        let mut reply = respond(
            message,
            &connector::server(),
            || self.tools().iter().map(|tool| tool.definition.clone()).collect(),
            |name, arguments| match self.tools().iter().find(|tool| tool.definition["name"] == name) {
                Some(tool) => Ok(self.call(tool, arguments)),
                None => Err((-32602, format!("unknown tool: {name}"))),
            },
        )?;
        if message["method"] == "initialize" {
            reply["result"]["instructions"] = json!(described);
        }
        Some(reply)
    }

    fn tools_changed(&self) -> bool {
        let Some(records) = self.records() else { return false };
        let listed = self.listed.lock().unwrap_or_else(PoisonError::into_inner);
        listed.as_ref().is_some_and(|known| !unchanged(&known.records, &records))
    }
}

pub fn for_runs(store: Arc<Store>, hub: Arc<Connectors>, runtime: tokio::runtime::Handle) -> app::ConnectorMcp {
    app::ConnectorMcp::new(move |ask| {
        let declared: Vec<Resource> =
            orchestrator::mcp_resources::declared().into_iter().filter(|resource| resource.runs).collect();
        let owner = ask.owner.clone().unwrap_or_else(|| domain::principal::LOCAL_USER.to_owned());
        let endpoint = RunConnectors {
            store: Arc::clone(&store),
            hub: Arc::clone(&hub),
            runtime: runtime.clone(),
            known: app::env_secrets(&ask.folder),
            declared,
            owner,
            ask,
            listed: Mutex::default(),
        };
        (!endpoint.declared.is_empty()).then(|| LocalMcp::new(connector::server(), Arc::new(endpoint)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIXEL: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    #[test]
    fn a_picture_in_an_answer_becomes_an_image_and_leaves_the_text() {
        let mut value =
            json!({ "name": "Home", "picture": { "media_type": "image/png", "data": PIXEL }, "data": "kept" });
        let mut images = Vec::new();
        pictured(&mut value, &mut images);
        assert_eq!(value, json!({ "name": "Home", "picture": "attached as an image", "data": "kept" }));
        assert_eq!(images, [json!({ "type": "image", "mimeType": "image/png", "data": PIXEL })]);
    }
}
