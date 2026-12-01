use super::*;

pub fn together(id: &str, store: &Arc<Store>, key: &[u8]) -> Together {
    Together {
        id: id.to_owned(),
        store: Arc::clone(store),
        secrets: Arc::new(app::InMemorySecretStore::default()),
        key: Some(key.to_vec()),
        address: None,
        http: reqwest::Client::builder().no_proxy().build().expect("client"),
        runtime: tokio::runtime::Handle::current(),
        nonces: sign::Nonces::default(),
        verified: "v".to_owned(),
        places: Mutex::default(),
        lines: Mutex::default(),
        steps: Mutex::default(),
        nodes: Mutex::default(),
        silent: Mutex::default(),
        timing: Timing { lease: Duration::from_secs(15), renew: Duration::from_secs(3) },
    }
}

impl Together {
    pub fn seal_with(&mut self, secrets: Arc<dyn app::SecretStore>) {
        self.secrets = secrets;
    }
}
