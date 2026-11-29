use database::args;
use domain::routing_rules::AiRule;

use crate::{Result, Store};

impl Store {
    pub fn ai_rules(&self) -> Result<Vec<AiRule>> {
        let kept: Vec<String> = self.read(|conn| Ok(conn.all("SELECT data FROM ai_rules ORDER BY position", &[])?))?;
        kept.iter().map(|text| Ok(serde_json::from_str(text)?)).collect()
    }

    pub fn set_ai_rules(&self, rules: &[AiRule]) -> Result<()> {
        let rows: Vec<(i64, String, String)> = rules
            .iter()
            .enumerate()
            .map(|(at, rule)| {
                Ok((i64::try_from(at).unwrap_or(i64::MAX), rule.id.clone(), serde_json::to_string(rule)?))
            })
            .collect::<Result<_>>()?;
        self.write(|conn| {
            conn.execute("DELETE FROM ai_rules", &[])?;
            for (position, id, data) in rows {
                conn.execute(
                    "INSERT INTO ai_rules (position, id, data) VALUES (?1, ?2, ?3)",
                    args![position, id, data],
                )?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use domain::routing_rules::{AiRule, Subject};

    use crate::Store;

    fn rule(id: &str) -> AiRule {
        let text = format!(r#"{{"id":"{id}","name":"{id}","accounts":["p:{id}"]}}"#);
        let mut rule: AiRule = serde_json::from_str(&text).expect("rule");
        rule.subjects = vec![Subject::org()];
        rule
    }

    #[test]
    fn the_rules_keep_the_order_the_administrator_gave_and_a_save_replaces_them() {
        let store = Store::in_memory(100).expect("store");
        assert!(store.ai_rules().expect("none").is_empty());
        store.set_ai_rules(&[rule("b"), rule("a")]).expect("saved");
        let ids = |store: &Store| store.ai_rules().expect("read").into_iter().map(|rule| rule.id).collect::<Vec<_>>();
        assert_eq!(ids(&store), ["b", "a"]);
        store.set_ai_rules(&[rule("c")]).expect("replaced");
        assert_eq!(ids(&store), ["c"]);
        assert_eq!(store.ai_rules().expect("read")[0], rule("c"));
    }
}
