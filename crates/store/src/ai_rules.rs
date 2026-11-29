use database::{Conn, args};
use domain::routing_rules::{self, AccountSetting, Pool, RoutingBook};
use serde_json::Value;

use crate::{Result, Store};

fn ordered(rows: &[(String, String)]) -> Vec<(i64, String, String)> {
    rows.iter()
        .enumerate()
        .map(|(at, (id, data))| (i64::try_from(at).unwrap_or(i64::MAX), id.clone(), data.clone()))
        .collect()
}

fn put(conn: &mut dyn Conn, table: &str, rows: Vec<(i64, String, String)>) -> database::Result<()> {
    conn.execute(&format!("DELETE FROM {table}"), &[])?;
    for (position, id, data) in rows {
        conn.execute(
            &format!("INSERT INTO {table} (position, id, data) VALUES (?1, ?2, ?3)"),
            args![position, id, data],
        )?;
    }
    Ok(())
}

impl Store {
    pub fn ai_routing(&self) -> Result<RoutingBook> {
        let (rules, pools, accounts): (Vec<String>, Vec<String>, Vec<String>) = self.read(|conn| {
            Ok((
                conn.all("SELECT data FROM ai_rules ORDER BY position", &[])?,
                conn.all("SELECT data FROM ai_pools ORDER BY position", &[])?,
                conn.all("SELECT data FROM ai_accounts ORDER BY account", &[])?,
            ))
        })?;
        let rows: Vec<Value> =
            rules.iter().map(|text| serde_json::from_str(text)).collect::<serde_json::Result<_>>()?;
        let pools: Vec<Pool> =
            pools.iter().map(|text| serde_json::from_str(text)).collect::<serde_json::Result<_>>()?;
        let mut accounts: Vec<AccountSetting> =
            accounts.iter().map(|text| serde_json::from_str(text)).collect::<serde_json::Result<_>>()?;
        let (rules, upgraded) = routing_rules::upgraded(rows, &mut accounts)?;
        let book = RoutingBook { rules, pools, accounts };
        if upgraded {
            self.set_ai_routing(&book)?;
        }
        Ok(book)
    }

    pub fn set_ai_routing(&self, book: &RoutingBook) -> Result<()> {
        let rules: Vec<(String, String)> =
            book.rules.iter().map(|rule| Ok((rule.id.clone(), serde_json::to_string(rule)?))).collect::<Result<_>>()?;
        let pools: Vec<(String, String)> =
            book.pools.iter().map(|pool| Ok((pool.id.clone(), serde_json::to_string(pool)?))).collect::<Result<_>>()?;
        let accounts: Vec<(String, String)> = book
            .accounts
            .iter()
            .map(|setting| Ok((setting.reference.clone(), serde_json::to_string(setting)?)))
            .collect::<Result<_>>()?;
        self.write(|conn| {
            put(conn, "ai_rules", ordered(&rules))?;
            put(conn, "ai_pools", ordered(&pools))?;
            conn.execute("DELETE FROM ai_accounts", &[])?;
            for (account, data) in accounts {
                conn.execute("INSERT INTO ai_accounts (account, data) VALUES (?1, ?2)", args![account, data])?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use domain::routing_rules::{AccountSetting, AiRule, Pool, RoutingBook, Spread};

    use crate::Store;

    fn rule(id: &str) -> AiRule {
        AiRule { id: id.into(), uses: vec![format!("p:{id}")], ..AiRule::default() }
    }

    #[test]
    fn the_book_keeps_the_order_the_administrator_gave_and_a_save_replaces_it() {
        let store = Store::in_memory(100).expect("store");
        assert_eq!(store.ai_routing().expect("none"), RoutingBook::default());
        let book = RoutingBook {
            rules: vec![rule("b"), rule("a")],
            pools: vec![Pool { id: "z".into(), name: "Z".into(), accounts: vec!["p:a".into()] }, Pool::default()],
            accounts: vec![AccountSetting { reference: "p:a".into(), usage_cap: Some(80) }],
        };
        store.set_ai_routing(&book).expect("saved");
        assert_eq!(store.ai_routing().expect("read"), book);
        let only = RoutingBook { rules: vec![rule("c")], ..RoutingBook::default() };
        store.set_ai_routing(&only).expect("replaced");
        assert_eq!(store.ai_routing().expect("read"), only);
    }

    #[test]
    fn rules_saved_in_the_old_shape_are_read_in_the_new_one_and_kept_that_way() {
        let store = Store::in_memory(100).expect("store");
        let old = r#"{"id":"o","name":"O","subjects":[{"kind":"org"}],"role":null,"accounts":["p:1"],
            "model":null,"spread":"rotate","usageCap":75,"fallsBack":false}"#;
        store
            .write(|conn| {
                conn.execute("INSERT INTO ai_rules (position, id, data) VALUES (0, 'o', ?1)", database::args![old])?;
                Ok(())
            })
            .expect("an old row");
        let book = store.ai_routing().expect("read");
        assert_eq!((book.rules[0].uses.clone(), book.rules[0].spread), (vec!["p:1".to_owned()], Spread::Rotate));
        assert_eq!(book.cap("p:1"), Some(75));
        let kept: Vec<String> = store.read(|conn| Ok(conn.all("SELECT data FROM ai_rules", &[])?)).expect("rows");
        assert!(kept[0].contains("\"use\"") && !kept[0].contains("subjects"), "{kept:?}");
        assert_eq!(store.ai_routing().expect("again"), book);
    }
}
