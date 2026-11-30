use std::path::PathBuf;
use std::sync::{LazyLock, PoisonError, RwLock};

use serde_json::Value;

use crate::permission::Effect;

pub trait DeviceRelay: Send + Sync + std::fmt::Debug {
    fn call(&self, session: &str, kind: &str, message: Value) -> Result<Value, String>;
    fn list(&self, session: &str, kind: &str) -> Vec<Value>;
    fn choose(&self, session: &str, kind: &str, device: &str) -> Result<Value, String>;
    fn pair(&self, session: &str, kind: &str) -> Result<Value, String>;
    fn upload(&self, paths: &[String], roots: &[PathBuf]) -> Result<Value, String>;
    fn save(&self, name: &str, base64: &str) -> Result<String, String>;
    fn remember(&self, kind: &str, key: &str, value: Value);
    fn recall(&self, kind: &str, key: &str) -> Value;
    fn shared(&self) -> Vec<PathBuf>;
}

static DECLARED: LazyLock<RwLock<Vec<String>>> = LazyLock::new(RwLock::default);

pub fn server_name(kind: &str) -> String {
    let kind: String = kind.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("{}_{kind}", brand::COMMAND.replace('-', "_"))
}

pub fn declare(server: &str) {
    let mut declared = DECLARED.write().unwrap_or_else(PoisonError::into_inner);
    if !declared.iter().any(|known| known == server) {
        declared.push(server.to_owned());
    }
}

pub fn is_device(server: &str) -> bool {
    DECLARED.read().unwrap_or_else(PoisonError::into_inner).iter().any(|known| known == server)
}

pub fn is_device_effect(effect: &Effect) -> bool {
    matches!(effect, Effect::Remote { server } if is_device(server))
}

pub fn effects(server: &str, sites: &[Option<String>]) -> Vec<Effect> {
    let mut effects = vec![Effect::Remote { server: server.to_owned() }];
    let mut seen = Vec::new();
    for host in sites {
        if !seen.contains(host) {
            seen.push(host.clone());
            effects.push(Effect::Fetch { host: host.clone() });
        }
    }
    effects
}

pub fn subject(sites: &[Option<String>]) -> Option<String> {
    let named: Vec<String> = sites.iter().map(|host| host.clone().unwrap_or_else(|| "?".to_owned())).collect();
    (!named.is_empty()).then(|| named.join(", "))
}

pub fn approved_sites() -> Vec<String> {
    crate::permission::allowed::global().map(|allowed| allowed.sites()).unwrap_or_else(|| vec!["*".to_owned()])
}

pub fn site_of(text: &str) -> Option<String> {
    let written = if text.contains("://") { text.to_owned() } else { format!("https://{text}") };
    crate::site::site(&written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_server_is_named_by_its_kind_and_is_known_once_declared() {
        let server = server_name("probe-kind");
        assert!(server.ends_with("_probe_kind"));
        assert!(!is_device(&server));
        declare(&server);
        declare(&server);
        assert!(is_device(&server));
        assert!(is_device_effect(&Effect::Remote { server }));
        assert!(!is_device_effect(&Effect::Remote { server: "board".into() }));
    }

    #[test]
    fn the_sites_of_a_call_become_one_fetch_each_and_name_the_subject() {
        let sites = [Some("a.dev".to_owned()), None, Some("a.dev".to_owned())];
        let found = effects("s", &sites);
        assert_eq!(found.len(), 3);
        assert_eq!(found[1], Effect::Fetch { host: Some("a.dev".into()) });
        assert_eq!(subject(&sites).as_deref(), Some("a.dev, ?, a.dev"));
        assert_eq!(subject(&[]), None);
        assert_eq!(site_of("docs.rs/serde").as_deref(), Some("docs.rs"));
    }
}
