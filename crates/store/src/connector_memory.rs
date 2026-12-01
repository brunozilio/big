use database::{Conn, args};
use serde_json::Value;

use crate::{Result, Store};

const FOUND: &str = "SELECT value FROM connector_memory WHERE connection = ?1 AND name = ?2";

fn put(conn: &mut dyn Conn, connection: &str, name: &str, value: &str) -> database::Result<()> {
    conn.execute(
        "INSERT INTO connector_memory (connection, name, value) VALUES (?1, ?2, ?3)
         ON CONFLICT (connection, name) DO UPDATE SET value = excluded.value",
        args![connection, name, value],
    )?;
    Ok(())
}

impl Store {
    pub fn connector_memory(&self, connection: &str, name: &str) -> Result<Option<String>> {
        self.read(|conn| Ok(conn.one(FOUND, args![connection, name])?))
    }

    pub fn set_connector_memory(&self, connection: &str, name: &str, value: &str) -> Result<()> {
        self.write(|conn| Ok(put(conn, connection, name, value)?))
    }

    pub fn swap_connector_memory(&self, connection: &str, name: &str, seen: &Value, value: &Value) -> Result<bool> {
        let text = serde_json::to_string(value)?;
        self.write(|conn| {
            let kept: Option<String> = conn.one(FOUND, args![connection, name])?;
            let kept: Value = kept.map_or(Ok(Value::Null), |kept| serde_json::from_str(&kept))?;
            if kept != *seen {
                return Ok(false);
            }
            put(conn, connection, name, &text)?;
            Ok(true)
        })
    }
}
