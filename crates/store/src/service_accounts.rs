use database::args;

use crate::{Result, Store};

impl Store {
    pub fn service_owner(&self, key: &str) -> Result<Option<String>> {
        self.read(|conn| Ok(conn.one("SELECT owner FROM service_accounts WHERE key = ?1", args![key])?))
    }

    pub fn ensure_service_owner(&self, key: &str, default: &str) -> Result<String> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO service_accounts (key, owner) VALUES (?1, ?2) ON CONFLICT (key) DO NOTHING",
                args![key, default],
            )?;
            Ok(conn.one("SELECT owner FROM service_accounts WHERE key = ?1", args![key])?.unwrap_or_default())
        })
    }

    pub fn set_service_owner(&self, key: &str, owner: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO service_accounts (key, owner) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET owner = excluded.owner",
                args![key, owner],
            )?;
            Ok(())
        })
    }

    pub fn service_accounts(&self) -> Result<Vec<(String, String)>> {
        self.read(|conn| {
            let rows = conn.query("SELECT key, owner FROM service_accounts ORDER BY key", &[])?;
            Ok(rows.iter().map(|row| Ok((row.get(0)?, row.get(1)?))).collect::<database::Result<_>>()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::Store;

    #[test]
    fn an_account_gets_its_default_owner_once_and_can_be_moved_later() {
        let store = Store::in_memory(100).expect("store");
        let key = "service:workflow:entrega";
        assert_eq!(store.ensure_service_owner(key, "org").expect("first"), "org");
        assert_eq!(store.ensure_service_owner(key, "group:b").expect("again"), "org");
        store.set_service_owner(key, "group:a").expect("moved");
        assert_eq!(store.service_owner(key).expect("read"), Some("group:a".to_owned()));
        assert_eq!(store.service_accounts().expect("listed").len(), 1);
    }
}
