use std::time::Duration;

use content::generation::{self, Generation};
use database::{Conn, args};

use crate::Reach;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn kept_ms() -> i64 {
    i64::try_from(brand::content::SESSION_DAYS.number(1..=36_500, 180)).unwrap_or(180) * DAY_MS
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unready {
    Behind(String),
    Failed(String),
}

fn known(conn: &mut dyn Conn, session: &str) -> database::Result<Option<String>> {
    conn.one("SELECT generation FROM content_sessions WHERE session = ?1", args![session])
}

pub fn turn_begins(reach: &dyn Reach, session: &str, wait: Duration) -> Result<(), Unready> {
    if generation::current().is_none() {
        return Ok(());
    }
    let failed = |error: database::Error| Unready::Failed(error.to_string());
    let before = reach.database().read(|conn| known(conn, session)).map_err(failed)?;
    if let Some(text) = &before {
        let wanted: Generation = serde_json::from_str(text).map_err(|error| Unready::Failed(error.to_string()))?;
        generation::reached(&wanted, wait).map_err(|behind| Unready::Behind(behind.to_string()))?;
    }
    let here = serde_json::to_string(&generation::current().unwrap_or_default())
        .map_err(|error| Unready::Failed(error.to_string()))?;
    if before.as_ref() == Some(&here) {
        return Ok(());
    }
    let kept = reach.database().write(|conn| {
        let now = database::now_ms(conn)?;
        conn.execute(
            "INSERT INTO content_sessions (session, generation, began_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (session) DO UPDATE SET generation = excluded.generation, began_at = excluded.began_at",
            args![session, here, now],
        )?;
        conn.execute("DELETE FROM content_sessions WHERE began_at < ?1", args![now - kept_ms()])
    });
    kept.map(drop).map_err(failed)
}
