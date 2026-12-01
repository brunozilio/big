use connectors::Connectors;
use store::Store;

pub(crate) async fn narrow(store: &Store, connectors: &Connectors) {
    let Ok(records) = store.connections() else { return };
    for record in records {
        let Ok(offered) = connectors.offered_to(&crate::calls::connection(&record)).await else { continue };
        let offers = |name: &String| offered.capabilities.iter().any(|capability| capability.as_str() == name.as_str());
        if record.capabilities.iter().all(offers) {
            continue;
        }
        let narrowed = store.change_connection(&record.id, |kept| {
            if kept.provider == record.provider && kept.account == record.account {
                kept.capabilities.retain(offers);
            }
        });
        if let Err(error) = narrowed {
            tracing::warn!(%error, connection = %record.id, "the connection could not keep only what its sign-in offers");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use connectors::{
        AccountOption, ActionError, AuthSpec, Credentials, FakeHttp, Http, MemoryTokenStore, Offered, Provider,
        ProviderDescriptor, SystemClock, TokenForm, TokenKeeper, TokenSpec,
    };
    use domain::connection::{Capability, ProviderKey};
    use serde_json::{Value, json};

    use store::ConnectionRecord;

    use super::*;

    #[derive(Debug)]
    struct Narrow;

    #[async_trait]
    impl Provider for Narrow {
        fn descriptor(&self) -> ProviderDescriptor {
            ProviderDescriptor {
                key: ProviderKey::from("narrow"),
                name: "Narrow".into(),
                logo: String::new(),
                capabilities: vec![Capability::from("mcp"), Capability::from("observability")],
                auth: AuthSpec::Token(TokenSpec { fields: Vec::new(), form: TokenForm::default() }),
                actions: Vec::new(),
            }
        }

        async fn call(&self, _: &dyn Http, _: &Credentials, _: &str, _: &Value, _: &str) -> Result<Value, ActionError> {
            Ok(Value::Null)
        }

        async fn accounts(&self, _: &dyn Http, _: &Credentials) -> Result<Vec<AccountOption>, ActionError> {
            Ok(Vec::new())
        }

        fn offered(&self, _method: Option<&str>) -> Option<Offered> {
            Some(Offered { capabilities: vec![Capability::from("mcp")], actions: Vec::new() })
        }
    }

    fn record(id: &str, provider: &str, capabilities: &[&str]) -> ConnectionRecord {
        ConnectionRecord {
            id: id.into(),
            provider: provider.into(),
            label: id.into(),
            account: None,
            capabilities: capabilities.iter().map(|name| (*name).to_owned()).collect(),
            settings: json!({}),
        }
    }

    #[tokio::test]
    async fn a_connection_kept_from_before_loses_what_its_sign_in_does_not_offer() {
        let store = Store::in_memory(0).expect("store");
        store.save_connection(&record("c-1", "narrow", &["mcp", "observability"])).expect("saved");
        store.save_connection(&record("c-2", "nobody", &["code"])).expect("saved");
        let http = Arc::new(FakeHttp::new());
        let keeper = TokenKeeper::new(Arc::new(MemoryTokenStore::new()), http.clone(), Arc::new(SystemClock));
        let hub = Connectors::from_providers(vec![Arc::new(Narrow)], http, keeper);
        narrow(&store, &hub).await;
        let kept = store.connections().expect("connections");
        let of = |id: &str| kept.iter().find(|found| found.id == id).map(|found| found.capabilities.clone());
        assert_eq!(of("c-1"), Some(vec!["mcp".to_owned()]));
        assert_eq!(of("c-2"), Some(vec!["code".to_owned()]));
    }
}
