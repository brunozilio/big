use domain::model_roles::{ModelRoles, Tiers};

use crate::prompt::settings::{ModelKey, Settings};

pub fn merged(tiers: &Tiers, asked: &ModelRoles, settings: &Settings) -> ModelRoles {
    layered(tiers, asked, settings.models.iter())
}

pub fn of_chore(tiers: &Tiers, request: &domain::PromptRequest) -> ModelRoles {
    let settings = crate::prompt::settings::load(&crate::scope::Scope::of(request.folder())).unwrap_or_else(|error| {
        tracing::warn!(%error, "the settings do not load; the models they set are left out");
        Settings::default()
    });
    let named = settings.models.iter().filter(|(key, _)| *key != ModelKey::SmallModel);
    layered(tiers, &request.session.roles, named)
}

fn layered<'a>(
    tiers: &Tiers,
    asked: &ModelRoles,
    set: impl Iterator<Item = &'a (ModelKey, Option<String>)>,
) -> ModelRoles {
    let mut roles = ModelRoles::default();
    for (key, model) in set {
        let role = match key {
            ModelKey::SmallModel => Some(tiers.background_key()),
            ModelKey::Named(name) => tiers.role_named(name),
        };
        if let Some(role) = role {
            roles.set(&role, model.clone());
        }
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

    fn set(key: ModelKey) -> Settings {
        Settings { models: vec![(key, Some("haiku".into()))], ..Settings::default() }
    }

    #[test]
    fn what_the_session_asks_for_wins_over_the_settings_files() {
        let settings = set(ModelKey::SmallModel);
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
        let settings = set(ModelKey::SmallModel);
        assert_eq!(merged(&tiers, &ModelRoles::default(), &settings).get("chores"), Some("haiku"));
        let mut stored = ModelRoles::default();
        stored.set("small", Some("zeta-mini".into()));
        assert_eq!(merged(&tiers, &stored, &settings).get("chores"), Some("zeta-mini"));
        let without = merged(&Tiers::default(), &ModelRoles::default(), &settings);
        assert_eq!(without.iter().collect::<Vec<_>>(), [("purpose:background", "haiku")]);
        let new = |name: &str| merged(&tiers, &ModelRoles::default(), &set(ModelKey::Named(name.into())));
        for name in ["background", "small", "chores"] {
            assert_eq!(new(name).get("chores"), Some("haiku"), "{name}");
        }
        assert_eq!(new("Title").iter().collect::<Vec<_>>(), [("purpose:title", "haiku")]);
        assert!(new("nothing").is_empty());
    }
}
