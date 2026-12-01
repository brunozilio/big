use database::args;

use crate::{Result, Store};

impl Store {
    pub fn keep_server_token(&self, kind: &str, token: &str, now: i64, expires: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM server_tokens WHERE expires <= ?1", args![now])?;
            conn.execute(
                "INSERT INTO server_tokens (token, kind, expires) VALUES (?1, ?2, ?3)
                 ON CONFLICT (token) DO UPDATE SET kind = excluded.kind,
                 expires = CASE WHEN server_tokens.expires < excluded.expires
                   THEN excluded.expires ELSE server_tokens.expires END",
                args![token, kind, expires],
            )?;
            Ok(())
        })
    }

    pub fn server_token(&self, kind: &str, token: &str, now: i64) -> Result<Option<i64>> {
        self.read(|conn| {
            Ok(conn.one(
                "SELECT expires FROM server_tokens WHERE token = ?1 AND kind = ?2 AND expires > ?3",
                args![token, kind, now],
            )?)
        })
    }
}
