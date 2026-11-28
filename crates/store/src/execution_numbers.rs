use database::args;

use crate::{Result, Store};

impl Store {
    pub fn execution_number(&self, identity: &str) -> Result<i64> {
        self.write(|conn| {
            if let Some(found) =
                conn.one("SELECT number FROM execution_numbers WHERE identity = ?1", args![identity])?
            {
                return Ok(found);
            }
            let next: i64 =
                conn.one("SELECT COALESCE(MAX(number), 0) + 1 FROM execution_numbers", &[])?.unwrap_or(1);
            conn.execute(
                "INSERT INTO execution_numbers (identity, number) VALUES (?1, ?2) ON CONFLICT (identity) DO NOTHING",
                args![identity, next],
            )?;
            Ok(conn.one("SELECT number FROM execution_numbers WHERE identity = ?1", args![identity])?.unwrap_or(next))
        })
    }
}
