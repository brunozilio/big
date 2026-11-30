use domain::model_roles::{ModelRoles, Tiers};

pub fn of_chore(tiers: &Tiers, request: &domain::PromptRequest) -> ModelRoles {
    request.session.roles.settled(tiers)
}

pub fn fallbacks(session: &domain::SessionConfig) -> Vec<String> {
    session.fallback_model.as_ref().map_or_else(|| session.fallbacks.clone(), |model| vec![model.clone()])
}

pub fn elsewhere(model: &str, current: domain::ModelProvider) -> bool {
    let known: Vec<&str> = crate::providers::all().iter().map(|provider| provider.id()).collect();
    domain::routing::route(model, &known).provider.is_some_and(|provider| provider != current.id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_stored_roles_reach_a_tier_that_was_renamed() {
        let tiers = Tiers::read(&json!([{ "name": "chores", "aliases": ["small"], "purposes": ["background"] }]));
        let mut request = domain::PromptRequest::plain("/work".into(), "go", domain::ModelOption::new("m", "M"));
        request.session.roles.set("small", Some("zeta-mini".into()));
        assert_eq!(of_chore(&tiers, &request).get("chores"), Some("zeta-mini"));
    }
}
