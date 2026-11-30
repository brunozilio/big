use super::{Config, Provider, ProviderError};
use domain::ModelOption;
use serde_json::Value;

pub const MAX_PAGES: usize = 100;
pub const PAGE_LIMIT: u64 = 8 << 20;

#[derive(Clone, PartialEq, Eq)]
pub struct Call {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub answered: Option<Value>,
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call").field("url", &self.url).finish_non_exhaustive()
    }
}

impl Call {
    pub fn get(provider: &dyn Provider, config: &Config, path: &str) -> Self {
        Self { url: format!("{}{path}", config.base(provider)), headers: config.headers(provider), body: None, answered: None }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub models: Vec<ModelOption>,
    pub next: Option<String>,
}

pub fn collect<E: From<ProviderError>>(
    provider: &dyn Provider,
    config: &Config,
    mut fetch: impl FnMut(&str) -> Result<Value, E>,
) -> Result<Vec<ModelOption>, E> {
    let mut out = Vec::new();
    let mut after = String::new();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..MAX_PAGES {
        let page = provider.page(config, &fetch(&after)?)?;
        out.extend(page.models);
        let Some(next) = page.next else {
            return Ok(provider.finish(config, out));
        };
        if next.is_empty() || next == after || !seen.insert(next.clone()) {
            return Err(ProviderError::Invalid("model pagination cursor did not advance".into()).into());
        }
        after = next;
    }
    Err(ProviderError::Invalid("model pagination page limit exceeded".into()).into())
}

pub fn option(provider: &dyn Provider, id: &str, label: String) -> ModelOption {
    option_of(provider.id(), id, label)
}

pub fn option_of(provider: &str, id: &str, label: String) -> ModelOption {
    ModelOption::new(format!("{provider}:{id}"), label).served_by(domain::ModelProvider::named(provider))
}

pub fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default().trim()
}

pub fn reasoning(model: &mut ModelOption, reasoning: bool) {
    if let Some(capabilities) = model.capabilities.as_mut() {
        capabilities.reasoning = reasoning;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::KEYED;
    use serde_json::json;

    #[test]
    fn pages_are_followed_until_the_last_and_a_repeated_cursor_is_refused() {
        let mut asked = Vec::new();
        let models = collect(&KEYED, &Config::default(), |after| {
            asked.push(after.to_owned());
            Ok::<_, ProviderError>(if after.is_empty() {
                json!({"data": [{"id": "a"}], "next": "p2"})
            } else {
                json!({"data": [{"id": "b"}]})
            })
        });
        assert_eq!(models.map(|m| m.len()), Ok(2));
        assert_eq!(asked, ["", "p2"]);
        let stuck = collect(&KEYED, &Config::default(), |_| Ok::<_, ProviderError>(json!({"data": [], "next": "x"})));
        assert!(stuck.is_err());
    }
}
