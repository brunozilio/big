use database::{Conn, Dialect, args};
use serde_json::Value;

use crate::{Result, Store};

const PUT: &str = "INSERT INTO preferences (key, value) VALUES (?1, ?2)
    ON CONFLICT (key) DO UPDATE SET value = excluded.value";
const FOUND: &str = "SELECT value FROM preferences WHERE key = ?1";

pub struct Preferences<'a>(&'a mut dyn Conn);

impl std::fmt::Debug for Preferences<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Preferences").finish_non_exhaustive()
    }
}

impl<'a> Preferences<'a> {
    pub(crate) fn over(conn: &'a mut dyn Conn) -> Self {
        Self(conn)
    }

    pub fn get(&mut self, key: &str) -> Result<Option<Value>> {
        let kept: Option<String> = self.0.one(FOUND, args![key])?;
        kept.map(|text| Ok(serde_json::from_str(&text)?)).transpose()
    }

    pub fn mark(&mut self, key: &str) -> Result<Option<String>> {
        let mark = marking(self.0.dialect());
        Ok(self.0.one(&format!("SELECT {mark} FROM preferences WHERE key = ?1"), args![key])?)
    }

    pub fn set(&mut self, key: &str, value: &Value) -> Result<()> {
        self.0.execute(PUT, args![key, serde_json::to_string(value)?])?;
        Ok(())
    }
}

fn marking(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Sqlite => "value",
        Dialect::Postgres => "encode(sha256(convert_to(value, 'UTF8')), 'hex')",
    }
}

impl Store {
    pub fn preference(&self, key: &str) -> Result<Option<Value>> {
        self.read(|conn| Preferences(conn).get(key))
    }

    pub fn set_preference(&self, key: &str, value: &Value) -> Result<()> {
        self.write(|conn| Preferences(conn).set(key, value))
    }

    pub fn preference_mark(&self, key: &str) -> Result<Option<String>> {
        self.read(|conn| Preferences(conn).mark(key))
    }

    pub fn preference_marked(&self, key: &str) -> Result<Option<(String, String)>> {
        self.read(|conn| {
            let mark = marking(conn.dialect());
            let row = conn.row(&format!("SELECT {mark}, value FROM preferences WHERE key = ?1"), args![key])?;
            Ok(row.map(|row| Ok::<_, database::Error>((row.get(0)?, row.get(1)?))).transpose()?)
        })
    }

    pub fn with_preferences<T: Send>(
        &self,
        work: impl FnOnce(&mut Preferences<'_>) -> Result<T> + Send,
    ) -> Result<T> {
        self.write(|conn| work(&mut Preferences(conn)))
    }
}
