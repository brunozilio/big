use std::sync::{Arc, Mutex};

use agent_engine::Engine;
use agent_engine::model::scripted::ScriptedModel;
use agent_engine::sessions::InMemorySessions;
use agent_engine::transcript::Block;
use domain::{EngineEvent, PromptRequest};

use crate::{Source, finish, start};

pub(crate) const SERVER: &str = r#"while IFS= read -r line; do
case "$line" in
*'"method":"initialize"'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}';;
*'"method":"tools/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping","inputSchema":{"type":"object"}}]}}';;
esac
done"#;

fn offered(repo: &std::path::Path) -> Vec<String> {
    offered_to(&crate::asked_in(repo, "hi"))
}

fn offered_to(request: &PromptRequest) -> Vec<String> {
    let model_api = Arc::new(ScriptedModel::new([ScriptedModel::reply(vec![Block::Text("Hi".into())])]));
    let engine =
        Engine::new(Arc::new(Source(Mutex::new(vec![model_api.clone()]))), Arc::new(InMemorySessions::default()));
    let events = finish(&start(&engine, request));
    assert!(matches!(events.last(), Some(EngineEvent::Completed { .. })), "{events:?}");
    agent_engine::tools::repl::within_reach(&model_api.asked()[0].tools)
}

#[test]
#[cfg(unix)]
fn the_host_s_server_reaches_a_run_and_files_in_the_project_s_folder_start_none() {
    let repo = tempfile::tempdir().expect("repo");
    std::fs::write(repo.path().join("server.sh"), SERVER).expect("server");
    let config = format!(
        r#"{{"mcpServers": {{"board": {{"command": "/bin/sh", "args": ["{}"]}}}}}}"#,
        repo.path().join("server.sh").display()
    );
    let folder = repo.path().join(brand::DIR);
    std::fs::create_dir_all(&folder).expect("dir");
    std::fs::write(folder.join("mcp.json"), &config).expect("config");
    assert!(!offered(repo.path()).iter().any(|name| name.starts_with("mcp__board__")), "no file there is read");

    let host = repo.path().join("host-servers.json");
    std::fs::write(&host, config).expect("host");
    let mut request = crate::asked_in(repo.path(), "hi");
    request.host.extensions = Some(domain::Extensions { mcp_config: Some(host), ..Default::default() });
    assert!(offered_to(&request).contains(&"mcp__board__ping".to_owned()));
}
