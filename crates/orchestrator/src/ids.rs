use domain::workflow::ItemId;

pub fn of(kind: &str, parts: &[&str]) -> ItemId {
    let text = format!("{kind}\u{1f}{}", parts.join("\u{1f}"));
    let half = |salt: &str| domain::factory::generation([(salt, text.as_str())]);
    let joined = format!("{}{}", half("first"), half("second"));
    ItemId::from(uuid::Uuid::parse_str(&joined).map_or(joined, |id| id.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_cause_always_gives_the_same_id_and_another_cause_gives_another() {
        let id = of("schedule", &["daily", "app:2026"]);
        assert_eq!(id, of("schedule", &["daily", "app:2026"]));
        assert_eq!(id.as_str().len(), 36);
        assert_ne!(id, of("schedule", &["daily", "app:2027"]));
        assert_ne!(id, of("event", &["daily", "app:2026"]));
        assert_ne!(of("a", &["b", "c"]), of("a", &["bc", ""]));
    }
}
