use std::sync::Arc;
use std::time::Duration;

use connectors::Connectors;
use connectors::contracts::{MCP, mcp};
use domain::mcp::RemoteMcp;
use serde_json::{Value, json};
use store::{ConnectionRecord, Store};

use crate::calls::connection;

const WAITS: Duration = Duration::from_secs(20);

fn offers_mcp(record: &ConnectionRecord) -> Option<&str> {
    let url = record.settings[mcp::URL].as_str().filter(|url| !url.is_empty())?;
    record.capabilities.iter().any(|capability| capability == MCP).then_some(url)
}

pub async fn servers(store: &Store, connectors: &Connectors, owner: &str) -> Vec<RemoteMcp> {
    let records = store.connections_of(owner).unwrap_or_default();
    let mut found = Vec::new();
    for record in &records {
        let Some(url) = offers_mcp(record) else { continue };
        let reached = connection(record);
        let token = connectors.access_token(&reached).await;
        match token.and_then(|token| Ok((token, connectors.identity(&reached.provider, &record.settings)?))) {
            Ok((token, client)) => {
                found.extend(RemoteMcp::named(&record.label, url, &token).map(|remote| remote.presented_as(client)));
            }
            Err(error) => {
                tracing::warn!(connection = %record.id, message = %error.message, "a connected MCP server is left out of the run");
            }
        }
    }
    found
}

pub async fn tools(store: &Store, connectors: &Connectors, owner: &str) -> Vec<Value> {
    let records = store.connections_of(owner).unwrap_or_default();
    let served = records.iter().filter(|record| offers_mcp(record).is_some()).map(|record| async move {
        let (reached, nothing) = (connection(record), json!({}));
        let asked = connectors.call(&reached, &record.settings, mcp::TOOLS, &nothing, "");
        let found = tokio::time::timeout(WAITS, asked).await.ok().and_then(Result::ok).unwrap_or_default();
        let server = domain::mcp::slug(&record.label);
        let names = found.as_array().into_iter().flatten().filter_map(|tool| tool["name"].as_str());
        let tool = |name: &str| {
            json!({ "value": domain::mcp::served_name(&server, name), "label": name, "group": record.label })
        };
        names.map(tool).collect::<Vec<_>>()
    });
    futures_util::future::join_all(served).await.into_iter().flatten().collect()
}

pub fn for_runs(store: Arc<Store>, connectors: Arc<Connectors>, runtime: tokio::runtime::Handle) -> app::ConnectedMcp {
    app::ConnectedMcp::new(move |owner| {
        let owner = owner.unwrap_or(domain::principal::LOCAL_USER);
        let found =
            async { tokio::time::timeout(WAITS, servers(&store, &connectors, owner)).await.unwrap_or_default() };
        std::thread::scope(|scope| scope.spawn(|| runtime.block_on(found)).join().unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use connectors::scripted::ScriptedProvider;
    use connectors::{FakeHttp, Grant, MemoryTokenStore, Provider, SystemClock, TokenKeeper};

    use super::*;

    fn record(id: &str, label: &str, capabilities: &[&str], settings: serde_json::Value) -> ConnectionRecord {
        ConnectionRecord {
            id: id.to_owned(),
            provider: if capabilities.contains(&MCP) { "mcp" } else { "board" }.to_owned(),
            label: label.to_owned(),
            account: Some(label.to_owned()),
            capabilities: capabilities.iter().map(|name| (*name).to_owned()).collect(),
            settings,
        }
    }

    async fn kept() -> (Arc<Store>, Arc<Connectors>) {
        let store = Arc::new(Store::in_memory(0).expect("store"));
        let tokens = Arc::new(MemoryTokenStore::new());
        let http = Arc::new(FakeHttp::new());
        let keeper = TokenKeeper::new(tokens, http.clone(), Arc::new(SystemClock));
        let folder = tempfile::tempdir().expect("folder");
        let dir = folder.path().join("connectors/mcp");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("index.ts"), include_str!("../../connectors/tests/fixtures/mcp.ts")).expect("mcp");
        let own = ScriptedProvider::load_in(Some(folder.path()), "connectors/mcp/index.ts").expect("mcp");
        let hub = Arc::new(Connectors::from_providers(vec![Arc::new(own) as Arc<dyn Provider>], http, keeper));
        let saved = [
            (record("m1", "Linear Prod", &[MCP], json!({ "url": "https://linear.test/mcp" })), Some("at-1")),
            (record("m2", "Aberto", &[MCP], json!({ "url": "http://localhost:9/mcp" })), Some("")),
            (record("m3", "Sem token", &[MCP], json!({ "url": "https://gone.test/mcp" })), None),
            (record("j1", "acme", &["desk"], json!({ "url": "https://acme.test" })), Some("jt")),
        ];
        for (record, token) in saved {
            store.save_connection(&record).expect("saved");
            if let Some(token) = token {
                let id = domain::connection::ConnectionId::from(record.id.as_str());
                hub.keeper().keep(&id, &Grant::bearer(token)).await.expect("kept");
            }
        }
        (store, hub)
    }

    #[tokio::test]
    async fn every_connected_mcp_server_goes_to_runs_with_its_current_token() {
        let (store, hub) = kept().await;
        let found = servers(&store, &hub, domain::principal::LOCAL_USER).await;
        let shown: Vec<(String, String, Option<String>)> =
            found.into_iter().map(|remote| (remote.name, remote.url, remote.token)).collect();
        assert_eq!(
            shown,
            [
                ("linear-prod".to_owned(), "https://linear.test/mcp".to_owned(), Some("at-1".to_owned())),
                ("aberto".to_owned(), "http://localhost:9/mcp".to_owned(), None),
            ]
        );
    }

    #[tokio::test]
    async fn a_run_reaches_each_server_with_the_identity_of_its_connection() {
        let (store, hub) = kept().await;
        let settings = json!({ "url": "https://picky.test/mcp", "client_name": "Other", "user_agent": "Other/2" });
        store.save_connection(&record("m4", "Picky", &[MCP], settings)).expect("saved");
        let id = domain::connection::ConnectionId::from("m4");
        hub.keeper().keep(&id, &Grant::bearer("pt")).await.expect("kept");
        let found = servers(&store, &hub, domain::principal::LOCAL_USER).await;
        let shown: Vec<(&str, String, Value)> = found
            .iter()
            .map(|remote| (remote.name.as_str(), remote.client.user_agent(), remote.client.mcp_client()))
            .collect();
        let product = json!({ "name": brand::NAME, "version": brand::VERSION });
        assert_eq!(
            shown,
            [
                ("linear-prod", brand::user_agent(), product.clone()),
                ("aberto", brand::user_agent(), product),
                ("picky", "Other/2".to_owned(), json!({ "name": "Other", "version": "1.0.0" })),
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn runs_ask_for_them_from_any_thread() {
        let (store, hub) = kept().await;
        let hook = for_runs(store, hub, tokio::runtime::Handle::current());
        let names = tokio::task::spawn_blocking(move || hook.servers(None).len()).await.expect("joined");
        assert_eq!(names, 2);
    }
}
