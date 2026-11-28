use database::args;

use crate::{Result, Store};

impl Store {
    pub fn grant(&self, grantor: &str, grantee: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO owner_grants (grantor, grantee) VALUES (?1, ?2) ON CONFLICT (grantor, grantee) DO NOTHING",
                args![grantor, grantee],
            )?;
            Ok(())
        })
    }

    pub fn revoke(&self, grantor: &str, grantee: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM owner_grants WHERE grantor = ?1 AND grantee = ?2", args![grantor, grantee])?;
            Ok(())
        })
    }

    pub fn grants_from(&self, grantor: &str) -> Result<Vec<String>> {
        self.read(|conn| {
            let rows = conn.query("SELECT grantee FROM owner_grants WHERE grantor = ?1 ORDER BY grantee", args![grantor])?;
            Ok(rows.iter().map(|row| row.get(0)).collect::<database::Result<_>>()?)
        })
    }

    pub fn grantors_of(&self, grantee: &str) -> Result<Vec<String>> {
        self.read(|conn| {
            let rows = conn.query("SELECT grantor FROM owner_grants WHERE grantee = ?1 ORDER BY grantor", args![grantee])?;
            Ok(rows.iter().map(|row| row.get(0)).collect::<database::Result<_>>()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::Store;

    #[test]
    fn a_grant_is_one_way_and_can_be_taken_back() {
        let store = Store::in_memory(100).expect("store");
        store.grant("team:a", "team:b").expect("granted");
        store.grant("team:a", "team:b").expect("again");
        assert_eq!(store.grants_from("team:a").expect("from"), vec!["team:b".to_owned()]);
        assert_eq!(store.grantors_of("team:b").expect("to"), vec!["team:a".to_owned()]);
        assert!(store.grantors_of("team:a").expect("reverse").is_empty());
        store.revoke("team:a", "team:b").expect("revoked");
        assert!(store.grantors_of("team:b").expect("after").is_empty());
    }
}
