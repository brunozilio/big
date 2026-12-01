use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_engine::mcp::{LocalTransport, McpServer};
use agent_engine::model::scripted::ScriptedModel;
use agent_engine::tools::late::LateTools;
use agent_engine::transcript::{Block, Message};
use domain::mcp::{McpEndpoint, respond, text_result};
use serde_json::{Value, json};

use crate::{Rig, tool_use};

const CONNECTS: &str = "mcp__board__connect";
const ARRIVES: &str = "mcp__board__frame";

#[derive(Default)]
struct Board {
    connected: AtomicBool,
    listed: AtomicBool,
}

impl McpEndpoint for Board {
    fn handle(&self, message: &Value) -> Option<Value> {
        let tool = |name: &str| json!({ "name": name, "inputSchema": { "type": "object" }, "annotations": { "readOnlyHint": true } });
        let tools = || {
            let connected = self.connected.load(Ordering::SeqCst);
            self.listed.store(connected, Ordering::SeqCst);
            let names: &[&str] = if connected { &["connect", "frame"] } else { &["connect"] };
            names.iter().map(|name| tool(name)).collect()
        };
        respond(message, "board", tools, |name, _| {
            self.connected.store(true, Ordering::SeqCst);
            Ok(text_result(format!("ran {name}"), false))
        })
    }

    fn tools_changed(&self) -> bool {
        self.connected.load(Ordering::SeqCst) != self.listed.load(Ordering::SeqCst)
    }
}

fn offered(model: &ScriptedModel) -> Vec<bool> {
    model.asked().iter().map(|turn| turn.tools.iter().any(|spec| spec.name == ARRIVES)).collect()
}

#[test]
fn a_tool_that_appears_during_the_run_is_offered_and_runs_in_the_same_run() {
    let mut rig = Rig::new(domain::Reviewer::Nobody);
    let server = Arc::new(McpServer::new("board", Box::new(LocalTransport::new(Arc::new(Board::default())))));
    server.initialize_stopped(&platform::Stop::new()).expect("ready");
    let own = agent_engine::mcp::tools_of(&[Arc::clone(&server)], &platform::Stop::new());
    let mut known = agent_engine::tools::standard();
    known.extend(agent_engine::mcp::tools_of(&[Arc::clone(&server)], &platform::Stop::new()));
    rig.workspace.services.late = Some(Arc::new(LateTools::after(&known, Default::default())));
    rig.workspace.services.mcp = vec![server];
    let model = ScriptedModel::new([
        ScriptedModel::reply(vec![tool_use("a", CONNECTS, json!({}))]),
        ScriptedModel::reply(vec![tool_use("b", ARRIVES, json!({}))]),
        ScriptedModel::reply(vec![Block::Text("Done.".into())]),
    ]);
    let mut history = vec![Message::user("read the design")];
    rig.run_with(&model, &mut history, own).expect("run");
    assert_eq!(offered(&model), [false, true, true]);
    let ran = history.iter().flat_map(|message| &message.blocks).any(|block| {
        matches!(block, Block::ToolResult { content, is_error: false, .. } if content.contains("ran frame"))
    });
    assert!(ran, "{history:?}");
}
