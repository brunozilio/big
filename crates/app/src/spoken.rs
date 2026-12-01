use std::time::Duration;

use agent_engine::tools::kept;
use database::{Conn, args};
use domain::said::Said;
use serde_json::Value;

use crate::db::Db;
use crate::db::codec::{from_json, json};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn kept_ms() -> i64 {
    i64::try_from(brand::messages::ANSWERS_DAYS.number(1..=36_500, 90)).unwrap_or(90) * DAY_MS
}

fn tries() -> i64 {
    i64::try_from(brand::messages::WAKE_TRIES.number(1..=1000, 8)).unwrap_or(8)
}

pub fn wake_again() -> Duration {
    brand::messages::WAKE_RETRY_SECONDS.seconds(1..=86_400, 60)
}

fn again_ms() -> i64 {
    i64::try_from(wake_again().as_millis()).unwrap_or(60_000)
}

pub struct Spoken {
    db: Db,
}

impl std::fmt::Debug for Spoken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Spoken").finish_non_exhaustive()
    }
}

fn shown(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn waiting(conn: &mut dyn Conn, session: &str) -> database::Result<Vec<Said>> {
    let sql = "SELECT id, text, wakeup, due FROM session_said WHERE session = ?1 ORDER BY seq, at, id";
    let rows = conn.query(sql, args![session])?;
    rows.iter()
        .map(|row| {
            let due = (row.get::<i64>(2)? != 0).then(|| row.get(3)).transpose()?;
            Ok(Said { id: row.get(0)?, text: row.get(1)?, due })
        })
        .collect()
}

impl Spoken {
    pub(crate) fn on(db: Db) -> Self {
        Self { db }
    }

    pub fn to_wake(&self) -> Result<Vec<String>, String> {
        let sql = "SELECT DISTINCT session FROM session_said
                   WHERE wakes = 1 AND again <= ?1 AND tried < ?2 AND (wakeup = 0 OR due <= ?3)";
        let found = self.db.read(|conn| {
            let now = database::now_ms(conn)?;
            conn.all::<String>(sql, args![now, tries(), now / 1000])
        });
        found.map_err(shown)
    }

    pub fn take_to_wake(&self, session: &str, wakeups: bool) -> Result<Vec<Said>, String> {
        let taken = self.db.write(|conn| {
            let now = database::now_ms(conn)?;
            let mut taken = Vec::new();
            for said in waiting(conn, session)? {
                if said.due.is_some_and(|due| !wakeups || due > now / 1000) {
                    continue;
                }
                let claimed = conn.execute(
                    "UPDATE session_said SET tried = tried + 1, again = ?2 + ?3 * (tried + 1)
                     WHERE id = ?1 AND wakes = 1 AND again <= ?2 AND tried < ?4",
                    args![said.id, now, again_ms(), tries()],
                )?;
                if claimed == 1 {
                    taken.push(said);
                }
            }
            Ok(taken)
        });
        taken.map_err(shown)
    }

    pub fn rests(&self, session: &str) -> Result<(), String> {
        let rested = self.db.write(|conn| {
            conn.execute("UPDATE session_said SET wakes = 0 WHERE session = ?1 AND wakeup = 0", args![session])
        });
        rested.map(drop).map_err(shown)
    }

    pub fn rests_for_good(&self, session: &str) -> Result<(), String> {
        let rested =
            self.db.write(|conn| conn.execute("UPDATE session_said SET wakes = 0 WHERE session = ?1", args![session]));
        rested.map(drop).map_err(shown)
    }

    pub fn answered(&self, session: &str) -> Result<Vec<Value>, String> {
        let found = self.db.read(|conn| {
            let sql = "SELECT body FROM session_answers WHERE session = ?1 ORDER BY at, id";
            conn.all::<String>(sql, args![session])?.iter().map(|body| from_json(0, body)).collect()
        });
        found.map_err(shown)
    }

    pub fn keep_answer(&self, session: &str, id: &str, body: &Value) -> Result<(), String> {
        let kept = self.db.write(|conn| {
            let now = database::now_ms(conn)?;
            conn.execute("DELETE FROM session_answers WHERE at < ?1", args![now - kept_ms()])?;
            conn.execute(
                "INSERT INTO session_answers (session, id, body, at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (session, id) DO UPDATE SET body = excluded.body",
                args![session, id, json(body)?, now],
            )
        });
        kept.map(drop).map_err(shown)
    }
}

impl kept::Spoken for Spoken {
    fn keep(&self, session: &str, said: &Said) -> Result<(), String> {
        let kept = self.db.write(|conn| {
            let now = database::now_ms(conn)?;
            conn.execute("DELETE FROM session_said WHERE at < ?1", args![now - kept_ms()])?;
            conn.execute(
                "INSERT INTO session_said (id, session, seq, wakeup, text, due, at)
                 VALUES (?1, ?2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM session_said WHERE session = ?2), ?3, ?4, ?5, ?6)
                 ON CONFLICT (id) DO NOTHING",
                args![said.id, session, i64::from(said.due.is_some()), said.text, said.due.unwrap_or_default(), now],
            )
        });
        kept.map(drop).map_err(shown)
    }

    fn waiting(&self, session: &str) -> Result<Vec<Said>, String> {
        self.db.read(|conn| waiting(conn, session)).map_err(shown)
    }

    fn heard(&self, session: &str, ids: &[String]) -> Result<(), String> {
        let heard = self.db.write(|conn| {
            for id in ids {
                conn.execute("DELETE FROM session_said WHERE session = ?1 AND id = ?2", args![session, id])?;
            }
            Ok(())
        });
        heard.map_err(shown)
    }
}

#[cfg(test)]
#[path = "spoken_tests.rs"]
mod tests;
