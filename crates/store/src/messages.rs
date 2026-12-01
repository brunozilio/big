use std::time::Duration;

use database::{Conn, Row, args, now_ms};

use crate::schema::next_seq;
use crate::{Result, Store};

const SENT: &str = "sent";
const DELIVERED: &str = "delivered";
const READ: &str = "read";
const POSTING: Duration = Duration::from_secs(30);
const DAY: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Letter {
    pub id: String,
    pub sender: String,
    pub sender_title: String,
    pub target: String,
    pub text: String,
    pub reply_to: Option<String>,
    pub exposure: String,
    pub by: Option<String>,
    pub state: String,
    pub posting: bool,
    pub at: i64,
    pub expires: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Posting<'a> {
    pub id: &'a str,
    pub sender: &'a str,
    pub sender_title: &'a str,
    pub target: &'a str,
    pub text: &'a str,
    pub reply_to: Option<&'a str>,
    pub exposure: &'a str,
    pub by: Option<&'a str>,
    pub keep: Duration,
    pub most: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Posted {
    Sent,
    Blocked,
    TooMany,
}

const COLUMNS: &str = "id, sender, sender_title, target, text, reply_to, exposure, person, state, at, expires, holder";

fn letter(row: &Row) -> database::Result<Letter> {
    Ok(Letter {
        id: row.get(0)?,
        sender: row.get(1)?,
        sender_title: row.get(2)?,
        target: row.get(3)?,
        text: row.get(4)?,
        reply_to: row.get(5)?,
        exposure: row.get(6)?,
        by: row.get(7)?,
        state: row.get(8)?,
        posting: row.get::<String>(11)? == row.get::<String>(0)?,
        at: row.get(9)?,
        expires: row.get(10)?,
    })
}

fn pair<'a>(one: &'a str, other: &'a str) -> (&'a str, &'a str) {
    if one <= other { (one, other) } else { (other, one) }
}

fn span(span: Duration) -> i64 {
    i64::try_from(span.as_millis()).unwrap_or(i64::MAX)
}

fn after(now: i64, kept: Duration) -> i64 {
    now.saturating_add(span(kept))
}

fn locked(conn: &mut dyn Conn, address: &str) -> Result<i64> {
    conn.execute(
        "INSERT INTO message_marks (address, heard, wakes, since) VALUES (?1, 0, 0, 0) ON CONFLICT DO NOTHING",
        args![address],
    )?;
    conn.execute("UPDATE message_marks SET heard = heard WHERE address = ?1", args![address])?;
    Ok(conn.one("SELECT heard FROM message_marks WHERE address = ?1", args![address])?.unwrap_or(0))
}

fn heard(conn: &mut dyn Conn, address: &str) -> Result<()> {
    conn.execute(
        "UPDATE message_marks SET wakes = 0, heard = (SELECT COALESCE(MAX(seq), 0) FROM messages) WHERE address = ?1",
        args![address],
    )?;
    Ok(())
}

fn refused(conn: &mut dyn Conn, asked: &Posting<'_>) -> Result<Option<Posted>> {
    let known: Option<i64> = conn.one("SELECT seq FROM messages WHERE id = ?1", args![asked.id])?;
    if known.is_some() {
        return Ok(Some(Posted::Sent));
    }
    let (one, other) = pair(asked.sender, asked.target);
    let first = locked(conn, one)?;
    let heard = locked(conn, other)?.max(first);
    let blocked: Option<i64> =
        conn.one("SELECT at FROM message_blocks WHERE one = ?1 AND other = ?2", args![one, other])?;
    if blocked.is_some() {
        return Ok(Some(Posted::Blocked));
    }
    if asked.by.is_some() {
        return Ok(None);
    }
    let since = now_ms(conn)?.saturating_sub(DAY);
    let sent: i64 = conn
        .one(
            "SELECT COUNT(*) FROM messages WHERE ((sender = ?1 AND target = ?2) OR (sender = ?2 AND target = ?1))
             AND seq > ?3 AND at > ?4 AND person IS NULL",
            args![one, other, heard, since],
        )?
        .unwrap_or(0);
    let most = i64::try_from(asked.most).unwrap_or(i64::MAX);
    Ok((sent >= most).then_some(Posted::TooMany))
}

impl Store {
    pub fn post_message(&self, asked: &Posting<'_>) -> Result<Posted> {
        self.write(|conn| {
            if let Some(refused) = refused(conn, asked)? {
                return Ok(refused);
            }
            let insert = format!(
                "INSERT INTO messages (id, sender, sender_title, target, text, reply_to, exposure, person, state, at,
                 expires, holder, held_until, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '{DELIVERED}', ?9, ?10, ?1, ?11, {}) ON CONFLICT (id) DO NOTHING",
                next_seq("messages")
            );
            let now = now_ms(conn)?;
            conn.execute(
                &insert,
                args![
                    asked.id,
                    asked.sender,
                    asked.sender_title,
                    asked.target,
                    asked.text,
                    asked.reply_to,
                    asked.exposure,
                    asked.by,
                    now,
                    after(now, asked.keep),
                    after(now, POSTING)
                ],
            )?;
            if asked.by.is_some() {
                heard(conn, asked.sender)?;
            }
            Ok(Posted::Sent)
        })
    }

    pub fn take_messages(&self, target: &str, holder: &str, hold: Duration) -> Result<Vec<Letter>> {
        let waiting = format!(
            "SELECT id FROM messages WHERE target = ?1 AND expires > ?2
             AND (state = '{SENT}' OR (state = '{DELIVERED}' AND held_until < ?2)) ORDER BY seq"
        );
        let ids: Vec<String> = self.read(|conn| {
            let now = now_ms(conn)?;
            Ok(conn.all(&waiting, args![target, now])?)
        })?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let take = format!(
            "UPDATE messages SET state = '{DELIVERED}', holder = ?2, held_until = ?3 WHERE id = ?1
             AND (state = '{SENT}' OR (state = '{DELIVERED}' AND held_until < ?4))"
        );
        let found = format!("SELECT {COLUMNS} FROM messages WHERE id = ?1");
        self.write(|conn| {
            let mut taken = Vec::new();
            let moment = now_ms(conn)?;
            let until = after(moment, hold);
            for id in &ids {
                if conn.execute(&take, args![id, holder, until, moment])? == 1 {
                    taken.extend(conn.row(&found, args![id])?.as_ref().map(letter).transpose()?);
                }
            }
            Ok(taken)
        })
    }

    pub fn read_messages(&self, holder: &str, ids: &[String]) -> Result<()> {
        let read = format!("UPDATE messages SET state = '{READ}', held_until = 0 WHERE id = ?1 AND holder = ?2");
        self.write(|conn| {
            for id in ids {
                conn.execute(&read, args![id, holder])?;
            }
            Ok(())
        })
    }

    pub fn settle_message(&self, id: &str) -> Result<bool> {
        let read = format!("UPDATE messages SET state = '{READ}', held_until = 0 WHERE id = ?1 AND state <> '{READ}'");
        self.write(|conn| Ok(conn.execute(&read, args![id])? == 1))
    }

    pub fn release_messages(&self, holder: &str) -> Result<()> {
        let free = format!(
            "UPDATE messages SET state = '{SENT}', holder = '', held_until = 0 WHERE holder = ?1 AND state = '{DELIVERED}'"
        );
        self.write(|conn| Ok(conn.execute(&free, args![holder]).map(|_| ())?))
    }

    pub fn awaited_messages(&self) -> Result<Vec<String>> {
        let waiting = format!(
            "SELECT DISTINCT target FROM messages WHERE expires > ?1
             AND (state = '{SENT}' OR (state = '{DELIVERED}' AND held_until < ?1))"
        );
        self.read(|conn| {
            let now = now_ms(conn)?;
            Ok(conn.all(&waiting, args![now])?)
        })
    }

    pub fn messages_of(&self, address: &str) -> Result<Vec<Letter>> {
        let all = format!("SELECT {COLUMNS} FROM messages WHERE sender = ?1 OR target = ?1 ORDER BY seq");
        self.read(|conn| {
            let rows = conn.query(&all, args![address])?;
            Ok(rows.iter().map(letter).collect::<database::Result<_>>()?)
        })
    }

    pub fn message(&self, id: &str) -> Result<Option<Letter>> {
        let found = format!("SELECT {COLUMNS} FROM messages WHERE id = ?1");
        self.read(|conn| Ok(conn.row(&found, args![id])?.as_ref().map(letter).transpose()?))
    }

    pub fn wrote_to(&self, sender: &str, target: &str) -> Result<bool> {
        let found: Option<i64> = self.read(|conn| {
            Ok(conn.one("SELECT seq FROM messages WHERE sender = ?1 AND target = ?2 LIMIT 1", args![sender, target])?)
        })?;
        Ok(found.is_some())
    }

    pub fn heard_from_person(&self, address: &str) -> Result<()> {
        self.write(|conn| {
            locked(conn, address)?;
            heard(conn, address)
        })
    }

    pub fn may_wake(&self, address: &str, most: usize) -> Result<bool> {
        let most = i64::try_from(most).unwrap_or(i64::MAX);
        self.write(|conn| {
            locked(conn, address)?;
            let now = now_ms(conn)?;
            conn.execute(
                "UPDATE message_marks SET wakes = 0, since = ?2 WHERE address = ?1 AND since < ?3",
                args![address, now, now.saturating_sub(DAY)],
            )?;
            let spent = "UPDATE message_marks SET wakes = wakes + 1 WHERE address = ?1 AND wakes < ?2";
            Ok(conn.execute(spent, args![address, most])? == 1)
        })
    }

    pub fn not_woken(&self, address: &str) -> Result<()> {
        self.write(|conn| {
            let given_back = "UPDATE message_marks SET wakes = wakes - 1 WHERE address = ?1 AND wakes > 0";
            Ok(conn.execute(given_back, args![address]).map(drop)?)
        })
    }

    pub fn clock(&self) -> Result<i64> {
        self.read(|conn| Ok(now_ms(conn)?))
    }

    pub fn block_messages(&self, one: &str, other: &str, person: &str) -> Result<()> {
        let (one, other) = pair(one, other);
        self.write(|conn| {
            let now = now_ms(conn)?;
            conn.execute(
                "INSERT INTO message_blocks (one, other, person, at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
                args![one, other, person, now],
            )?;
            Ok(())
        })
    }

    pub fn blocked_by(&self, one: &str, other: &str) -> Result<Option<String>> {
        let (one, other) = pair(one, other);
        self.read(|conn| {
            Ok(conn.one("SELECT person FROM message_blocks WHERE one = ?1 AND other = ?2", args![one, other])?)
        })
    }

    pub fn unblock_messages(&self, one: &str, other: &str) -> Result<()> {
        let (one, other) = pair(one, other);
        self.write(|conn| {
            conn.execute("DELETE FROM message_blocks WHERE one = ?1 AND other = ?2", args![one, other])?;
            Ok(())
        })
    }

    pub fn blocked_messages(&self, address: &str) -> Result<Vec<String>> {
        self.read(|conn| {
            Ok(conn.all(
                "SELECT CASE WHEN one = ?1 THEN other ELSE one END FROM message_blocks WHERE one = ?1 OR other = ?1",
                args![address],
            )?)
        })
    }

    pub fn forget_messages(&self, older_than: Duration) -> Result<u64> {
        self.write(|conn| {
            let cutoff = now_ms(conn)?.saturating_sub(span(older_than));
            Ok(conn.execute("DELETE FROM messages WHERE expires < ?1", args![cutoff])?)
        })
    }
}
