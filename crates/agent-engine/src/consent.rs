use std::sync::{Mutex, PoisonError};

use domain::permission::ConsentPolicy;
use serde_json::Value;

const FILE: &str = "safety/consent.ts";
const EXPORT: &str = "consent";

static KEPT: Mutex<Option<(String, ConsentPolicy)>> = Mutex::new(None);

pub fn policy() -> ConsentPolicy {
    let folder = content::folder();
    let source = content::user_text(folder.as_deref(), FILE).or_else(|| content::builtin_text(FILE));
    let Some(source) = source else {
        tracing::error!(file = FILE, "the consent policy is missing, so nothing is allowed for good");
        return ConsentPolicy::refusing();
    };
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, policy)) = kept.as_ref().filter(|(known, _)| *known == source) {
        return policy.clone();
    }
    let policy = policy_of(&source);
    *kept = Some((source, policy.clone()));
    policy
}

pub fn policy_of(source: &str) -> ConsentPolicy {
    match script::exported(FILE, source, EXPORT) {
        Ok(Value::Null) => ConsentPolicy::refusing(),
        Ok(value) => ConsentPolicy::of(Some(value)),
        Err(error) => {
            tracing::warn!(%error, file = FILE, "the consent policy did not load, so nothing is allowed for good");
            ConsentPolicy::refusing()
        }
    }
}

#[cfg(test)]
mod tests {
    use domain::permission::Lasting;

    use super::*;

    #[test]
    fn the_shipped_policy_keeps_an_always_for_thirty_days() {
        let policy = policy_of(&content::builtin_text(FILE).expect("shipped"));
        assert_eq!(policy.always("Bash"), Lasting::For(30 * 24 * 60 * 60));
    }

    #[test]
    fn a_policy_that_is_broken_or_says_nothing_offers_no_always() {
        assert_eq!(policy_of("export const consent = {;").always("Bash"), Lasting::Refused);
        assert_eq!(policy_of("export const other = 1;").always("Bash"), Lasting::Refused);
        let tools = "export const consent = { always: 60, tools: { 'mcp__x__*': 5 } };";
        assert_eq!(policy_of(tools).always("mcp__x__y"), Lasting::For(5));
    }
}
