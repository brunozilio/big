use database::{Conn, args};

use crate::log::now;
use crate::schema::next_seq;
use crate::{Result, Store};

const MOST_TRIES: i64 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub topic: &'static str,
    pub subject: String,
    pub item: String,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub topic: String,
    pub subject: String,
    pub item: String,
    pub data: String,
}

pub(crate) fn kept(conn: &mut dyn Conn, notices: &[Notice]) -> Result<()> {
    let insert = format!(
        "INSERT INTO pending_notices (topic, subject, item, data, tries, at, seq) VALUES (?1, ?2, ?3, ?4, 0, ?5, {})
         ON CONFLICT (topic, subject) DO NOTHING",
        next_seq("pending_notices")
    );
    for notice in notices {
        conn.execute(&insert, args![notice.topic, notice.subject, notice.item, notice.data, now()])?;
    }
    Ok(())
}

impl Store {
    pub fn pending_notices(&self) -> Result<Vec<Pending>> {
        self.read(|conn| {
            let rows =
                conn.query("SELECT topic, subject, item, data FROM pending_notices ORDER BY seq, topic, subject", &[])?;
            Ok(rows
                .iter()
                .map(|row| {
                    Ok(Pending { topic: row.get(0)?, subject: row.get(1)?, item: row.get(2)?, data: row.get(3)? })
                })
                .collect::<database::Result<_>>()?)
        })
    }

    pub fn settle_notice(&self, notice: &Pending) -> Result<()> {
        self.fenced(|conn| {
            conn.execute(
                "DELETE FROM pending_notices WHERE topic = ?1 AND subject = ?2",
                args![notice.topic, notice.subject],
            )?;
            Ok(())
        })
    }

    pub fn postpone_notice(&self, notice: &Pending) -> Result<bool> {
        self.fenced(|conn| {
            conn.execute(
                "UPDATE pending_notices SET tries = tries + 1 WHERE topic = ?1 AND subject = ?2",
                args![notice.topic, notice.subject],
            )?;
            let dropped = conn.execute(
                "DELETE FROM pending_notices WHERE topic = ?1 AND subject = ?2 AND tries >= ?3",
                args![notice.topic, notice.subject, MOST_TRIES],
            )?;
            Ok(dropped == 0)
        })
    }
}
