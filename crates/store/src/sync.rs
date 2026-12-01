use std::collections::HashSet;
use std::time::Duration;

use database::args;
use serde_json::Value;

use crate::log::now;
use crate::{Result, Store};

#[derive(Debug, Clone, Copy)]
pub struct KeptEvent<'a> {
    pub connection: &'a str,
    pub id: &'a str,
    pub kind: &'a str,
    pub event: &'a Value,
}

const MARK: &str = "INSERT INTO seen_events (connection, id, at) VALUES (?1, ?2, ?3)
     ON CONFLICT (connection, id) DO NOTHING";

const RENEW: &str = "UPDATE seen_events SET at = ?3 WHERE connection = ?1 AND id = ?2";

impl Store {
    pub fn mark_seen(&self, connection: &str, event: &str) -> Result<bool> {
        let inserted = self.fenced(|conn| Ok(conn.execute(MARK, args![connection, event, now()])?))?;
        Ok(inserted > 0)
    }

    pub fn was_seen(&self, connection: &str, event: &str) -> Result<bool> {
        let renewed = self.write(|conn| Ok(conn.execute(RENEW, args![connection, event, now()])?))?;
        Ok(renewed > 0)
    }

    pub fn seen_among(&self, connection: &str, events: &[String]) -> Result<HashSet<String>> {
        self.write(|conn| {
            let at = now();
            let mut seen = HashSet::new();
            for event in events {
                if conn.execute(RENEW, args![connection, event, at])? > 0 {
                    seen.insert(event.clone());
                }
            }
            Ok(seen)
        })
    }

    pub fn prune_seen(&self, retention: Duration) -> Result<usize> {
        let span = i64::try_from(retention.as_millis()).unwrap_or(i64::MAX);
        let cutoff = now().saturating_sub(span);
        let pruned = self.write(|conn| {
            Ok(conn.execute(
                "DELETE FROM seen_events WHERE at < ?1 AND at < COALESCE(
                    (SELECT moved FROM event_cursors WHERE event_cursors.connection = seen_events.connection), ?1)",
                args![cutoff],
            )?)
        })?;
        Ok(usize::try_from(pruned).unwrap_or(usize::MAX))
    }

    pub fn keep_event(&self, kept: &KeptEvent<'_>) -> Result<bool> {
        let text = serde_json::to_string(kept.event)?;
        let inserted = self.write(|conn| {
            Ok(conn.execute(
                "INSERT INTO kept_events (connection, id, kind, event, at) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (connection, id) DO NOTHING",
                args![kept.connection, kept.id, kept.kind, text, now()],
            )?)
        })?;
        Ok(inserted > 0)
    }

    pub fn kept_events_since(&self, kind: &str, at: i64) -> Result<Vec<(i64, Value)>> {
        let rows: Vec<(i64, String)> = self.read(|conn| {
            let rows = conn.query(
                "SELECT at, event FROM kept_events WHERE kind = ?1 AND at >= ?2 ORDER BY at, connection, id",
                args![kind, at],
            )?;
            Ok(rows.iter().map(|row| Ok((row.get(0)?, row.get(1)?))).collect::<database::Result<_>>()?)
        })?;
        rows.into_iter().map(|(at, text)| Ok((at, serde_json::from_str(&text)?))).collect()
    }

    pub fn prune_kept_events(&self, retention: Duration) -> Result<usize> {
        let cutoff = now().saturating_sub(i64::try_from(retention.as_millis()).unwrap_or(i64::MAX));
        let pruned = self.write(|conn| Ok(conn.execute("DELETE FROM kept_events WHERE at < ?1", args![cutoff])?))?;
        Ok(usize::try_from(pruned).unwrap_or(usize::MAX))
    }

    pub fn cursor(&self, connection: &str) -> Result<Option<String>> {
        self.read(|conn| Ok(conn.one("SELECT cursor FROM event_cursors WHERE connection = ?1", args![connection])?))
    }

    pub fn set_cursor(&self, connection: &str, cursor: &str) -> Result<()> {
        self.move_cursor(connection, self.cursor(connection)?.as_deref(), cursor).map(|_| ())
    }

    pub fn move_cursor(&self, connection: &str, from: Option<&str>, to: &str) -> Result<bool> {
        self.fenced(|conn| {
            let moved = match from {
                Some(from) => conn.execute(
                    "UPDATE event_cursors SET cursor = ?3, moved = ?4 WHERE connection = ?1 AND cursor = ?2",
                    args![connection, from, to, now()],
                )?,
                None => conn.execute(
                    "INSERT INTO event_cursors (connection, cursor, moved) VALUES (?1, ?2, ?3)
                     ON CONFLICT (connection) DO NOTHING",
                    args![connection, to, now()],
                )?,
            };
            Ok(moved > 0)
        })
    }
}
