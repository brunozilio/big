use database::args;
use sha2::{Digest, Sha256};

use crate::{Result, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lent<'a> {
    pub owner: &'a str,
    pub connection: &'a str,
    pub expires: i64,
}

pub(crate) fn hashed(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Store {
    pub fn put_loan(&self, token: &str, lent: Lent<'_>, now: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM git_lends WHERE expires <= ?1", args![now])?;
            conn.execute(
                "INSERT INTO git_lends (hash, owner, connection, expires) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (hash) DO UPDATE SET owner = excluded.owner, connection = excluded.connection,
                 expires = excluded.expires",
                args![hashed(token), lent.owner, lent.connection, lent.expires],
            )?;
            Ok(())
        })
    }

    pub fn loan(&self, token: &str, now: i64) -> Result<Option<(String, String)>> {
        self.read(|conn| {
            let sql = "SELECT owner, connection FROM git_lends WHERE hash = ?1 AND expires > ?2";
            let row = conn.row(sql, args![hashed(token), now])?;
            Ok(row.map(|row| Ok::<_, database::Error>((row.get(0)?, row.get(1)?))).transpose()?)
        })
    }

    pub fn renew_loan(&self, token: &str, expires: i64, now: i64) -> Result<bool> {
        let renewed = self.write(|conn| {
            let sql = "UPDATE git_lends SET expires = ?2 WHERE hash = ?1 AND expires > ?3";
            Ok(conn.execute(sql, args![hashed(token), expires, now])?)
        })?;
        Ok(renewed > 0)
    }

    pub fn revoke_loan(&self, token: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM git_lends WHERE hash = ?1", args![hashed(token)])?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use domain::principal::{Principal, UserId};

    use super::*;

    fn lent<'a>(owner: &'a str, connection: &'a str) -> Lent<'a> {
        Lent { owner, connection, expires: 100 }
    }

    #[test]
    fn a_token_is_kept_only_as_a_hash_and_ends_when_it_expires() {
        let store = Store::in_memory(0).expect("store");
        store.put_loan("secret", lent("ana", "c1"), 0).expect("token");
        let kept: Vec<String> =
            store.database().read(|conn| conn.all("SELECT hash FROM git_lends", &[])).expect("read");
        assert_eq!(kept.len(), 1);
        assert_ne!(kept[0], "secret");
        assert!(store.loan(&kept[0], 1).expect("read").is_none(), "the hash is not the token");
        assert_eq!(store.loan("secret", 99).expect("read"), Some(("ana".into(), "c1".into())));
        assert!(store.loan("secret", 100).expect("read").is_none());
        assert!(store.renew_loan("secret", 200, 99).expect("renewed"));
        assert!(store.loan("secret", 150).expect("read").is_some());
        assert!(!store.renew_loan("secret", 300, 200).expect("late"));
    }

    #[test]
    fn a_token_goes_away_with_its_connection_its_person_its_group_and_a_membership() {
        let store = Store::in_memory(0).expect("store");
        let ana = Principal { user: UserId("u-ana".into()), email: "a@x".into(), name: "Ana".into() };
        let held = |token: &str| store.loan(token, 1).expect("read").is_some();
        store.put_loan("t1", lent("u-ana", "c1"), 0).expect("token");
        store.delete_connection("c1").expect("deleted");
        assert!(!held("t1"));
        store.put_loan("t2", lent("u-ana", "c2"), 0).expect("token");
        store.remove_member("g", &ana.user).expect("left");
        assert!(!held("t2"));
        store.put_loan("t3", lent("u-ana", "c2"), 0).expect("token");
        store.remove_person(&ana.user).expect("removed");
        assert!(!held("t3"));
        store.put_loan("t4", lent("group:g", "c2"), 0).expect("token");
        store.delete_group("g").expect("deleted");
        assert!(!held("t4"));
    }
}
