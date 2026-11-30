use domain::model_roles::{ModelRoles, Tiers};

use crate::prompt::settings::Settings;

pub fn merged(tiers: &Tiers, asked: &ModelRoles, settings: &Settings) -> ModelRoles {
    let mut roles = ModelRoles::default();
    if let Some(background) = tiers.background() {
        roles.set(&background.name, settings.small_model.clone());
    }
    for (role, model) in asked.settled(tiers).iter() {
        roles.set(role, Some(model.to_owned()));
    }
    roles
}

pub fn fallbacks(session: &domain::SessionConfig, settings: &[String]) -> Vec<String> {
    match (&session.fallback_model, session.fallbacks.is_empty()) {
        (Some(model), _) => vec![model.clone()],
        (None, false) => session.fallbacks.clone(),
        (None, true) => settings.to_vec(),
    }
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
    fn what_the_session_asks_for_wins_over_the_settings_files() {
        let settings = Settings { small_model: Some("haiku".into()), ..Settings::default() };
        let mut asked = ModelRoles::default();
        asked.set("small", Some("zeta-mini".into()));
        asked.set("plan", Some("opus".into()));
        let roles = merged(&crate::tiers::current(), &asked, &settings);
        let all: Vec<(&str, &str)> = roles.iter().collect();
        assert_eq!(all, [("plan", "opus"), ("small", "zeta-mini")]);
    }

    #[test]
    fn the_settings_and_the_stored_roles_reach_a_tier_that_was_renamed() {
        let tiers = Tiers::read(&json!([{ "name": "chores", "aliases": ["small"], "purposes": ["background"] }]));
        let settings = Settings { small_model: Some("haiku".into()), ..Settings::default() };
        assert_eq!(merged(&tiers, &ModelRoles::default(), &settings).get("chores"), Some("haiku"));
        let mut stored = ModelRoles::default();
        stored.set("small", Some("zeta-mini".into()));
        assert_eq!(merged(&tiers, &stored, &settings).get("chores"), Some("zeta-mini"));
        assert_eq!(merged(&Tiers::default(), &ModelRoles::default(), &settings), ModelRoles::default());
    }
}
