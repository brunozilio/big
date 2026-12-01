use crate::{Conn, Database, Dialect, Result, args};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS claims (
    name TEXT PRIMARY KEY,
    holder TEXT NOT NULL,
    epoch BIGINT NOT NULL,
    until BIGINT NOT NULL
)";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Claim {
    pub name: String,
    pub holder: String,
    pub epoch: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub name: String,
    pub holder: String,
    pub epoch: i64,
    pub live: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behind {
    Freed,
    Serving(i64),
    Unknown,
}

const SERVING: &str = "serving:";

pub fn now_ms(conn: &mut dyn Conn) -> Result<i64> {
    let sql = match conn.dialect() {
        Dialect::Sqlite => "SELECT CAST(ROUND((julianday('now') - 2440587.5) * 86400000.0) AS INTEGER)",
        Dialect::Postgres => "SELECT CAST(FLOOR(EXTRACT(EPOCH FROM clock_timestamp()) * 1000) AS BIGINT)",
    };
    conn.one::<i64>(sql, &[])?.ok_or_else(|| crate::Error::decode("the database has no clock"))
}

pub fn prepare(conn: &mut dyn Conn) -> Result<()> {
    if conn.dialect() == Dialect::Postgres && conn.one::<bool>("SELECT to_regclass('claims') IS NOT NULL", &[])? == Some(true) {
        return Ok(());
    }
    conn.batch(TABLE)
}

fn written_holder(conn: &mut dyn Conn, name: &str, now: i64) -> Result<Option<String>> {
    conn.one("SELECT holder FROM claims WHERE name = ?1 AND until >= ?2", args![name, now])
}

fn served_until(conn: &mut dyn Conn, holder: &str) -> Result<Option<i64>> {
    let server = holder.split('.').next().unwrap_or(holder);
    conn.one("SELECT until FROM claims WHERE name = ?1", args![format!("{SERVING}{server}")])
}

impl Claim {
    pub fn take(db: &Database, name: &str, holder: &str, milliseconds: i64) -> Result<Option<Claim>> {
        db.write(|conn| Claim::take_in(conn, name, holder, milliseconds))
    }

    pub fn take_in(conn: &mut dyn Conn, name: &str, holder: &str, milliseconds: i64) -> Result<Option<Claim>> {
        prepare(conn)?;
        let now = now_ms(conn)?;
        let took = conn.execute(
            "INSERT INTO claims (name, holder, epoch, until) VALUES (?1, ?2, 1, ?3)
             ON CONFLICT (name) DO UPDATE SET holder = excluded.holder, until = excluded.until,
             epoch = CASE WHEN claims.holder = excluded.holder AND claims.until >= ?4 THEN claims.epoch ELSE claims.epoch + 1 END
             WHERE claims.holder = excluded.holder OR claims.until < ?4",
            args![name, holder, now + milliseconds, now],
        )?;
        if took == 0 {
            return Ok(None);
        }
        let epoch = conn.one::<i64>("SELECT epoch FROM claims WHERE name = ?1", args![name])?.unwrap_or(0);
        Ok(Some(Claim { name: name.to_owned(), holder: holder.to_owned(), epoch }))
    }

    pub fn serving(db: &Database, server: &str, milliseconds: i64) -> Result<Option<Claim>> {
        Claim::take(db, &format!("{SERVING}{server}"), server, milliseconds)
    }

    pub fn forget_servers(db: &Database, idle_ms: i64) -> Result<u64> {
        Claim::forget(db, SERVING, idle_ms)
    }

    pub fn behind(conn: &mut dyn Conn, name: &str) -> Result<Behind> {
        prepare(conn)?;
        let now = now_ms(conn)?;
        let Some(holder) = written_holder(conn, name, now)? else { return Ok(Behind::Freed) };
        match served_until(conn, &holder)? {
            None => Ok(Behind::Unknown),
            Some(until) if until >= now => Ok(Behind::Serving(until)),
            Some(_) => {
                conn.execute(
                    "UPDATE claims SET until = ?3 WHERE name = ?1 AND holder = ?2 AND until >= ?3",
                    args![name, holder, now - 1],
                )?;
                Ok(Behind::Freed)
            }
        }
    }

    pub fn take_among(
        db: &Database,
        (prefix, most): (&str, usize),
        name: &str,
        holder: &str,
        milliseconds: i64,
    ) -> Result<Option<Claim>> {
        db.write(|conn| {
            prepare(conn)?;
            let now = now_ms(conn)?;
            let others = conn.one::<i64>(
                "SELECT COUNT(*) FROM claims WHERE SUBSTR(name, 1, LENGTH(?1)) = ?1 AND until >= ?2 AND name <> ?3",
                args![prefix, now, name],
            )?;
            if usize::try_from(others.unwrap_or(0)).unwrap_or(usize::MAX) >= most {
                return Ok(None);
            }
            Claim::take_in(conn, name, holder, milliseconds)
        })
    }

    pub fn renew_all(db: &Database, holder: &str, milliseconds: i64) -> Result<Vec<Claim>> {
        db.transact(|conn| {
            prepare(conn)?;
            let now = now_ms(conn)?;
            conn.execute(
                "UPDATE claims SET until = ?2 WHERE holder = ?1 AND until >= ?3 AND until < ?2",
                args![holder, now + milliseconds, now],
            )?;
            let rows = conn.query(
                "SELECT name, epoch FROM claims WHERE holder = ?1 AND until >= ?2 ORDER BY name",
                args![holder, now],
            )?;
            rows.iter()
                .map(|row| Ok(Claim { name: row.get(0)?, holder: holder.to_owned(), epoch: row.get(1)? }))
                .collect()
        })
    }

    pub fn renew(&self, db: &Database, milliseconds: i64) -> Result<bool> {
        db.write(|conn| {
            prepare(conn)?;
            let now = now_ms(conn)?;
            let renewed = conn.execute(
                "UPDATE claims SET until = ?4 WHERE name = ?1 AND holder = ?2 AND epoch = ?3 AND until >= ?5",
                args![self.name, self.holder, self.epoch, now + milliseconds, now],
            )?;
            Ok(renewed > 0)
        })
    }

    pub fn stands(&self, conn: &mut dyn Conn) -> Result<bool> {
        prepare(conn)?;
        let now = now_ms(conn)?;
        let held = conn.one::<i64>(
            "SELECT COUNT(*) FROM claims WHERE name = ?1 AND holder = ?2 AND epoch = ?3 AND until >= ?4",
            args![self.name, self.holder, self.epoch, now],
        )?;
        Ok(held.unwrap_or(0) > 0)
    }

    pub fn holder_of(conn: &mut dyn Conn, name: &str) -> Result<Option<String>> {
        prepare(conn)?;
        let now = now_ms(conn)?;
        let Some(holder) = written_holder(conn, name, now)? else { return Ok(None) };
        let gone = served_until(conn, &holder)?.is_some_and(|until| until < now);
        Ok((!gone).then_some(holder))
    }

    pub fn release(&self, db: &Database) -> Result<()> {
        db.write(|conn| {
            prepare(conn)?;
            let now = now_ms(conn)?;
            conn.execute(
                "UPDATE claims SET until = ?4 WHERE name = ?1 AND holder = ?2 AND epoch = ?3 AND until >= ?4",
                args![self.name, self.holder, self.epoch, now - 1],
            )?;
            Ok(())
        })
    }

    pub fn held(db: &Database, prefix: &str) -> Result<Vec<Held>> {
        db.write(|conn| {
            prepare(conn)?;
            let now = now_ms(conn)?;
            let rows = conn.query(
                "SELECT name, holder, epoch, until FROM claims WHERE SUBSTR(name, 1, LENGTH(?1)) = ?1 ORDER BY name",
                args![prefix],
            )?;
            rows.iter()
                .map(|row| {
                    Ok(Held {
                        name: row.get(0)?,
                        holder: row.get(1)?,
                        epoch: row.get(2)?,
                        live: row.get::<i64>(3)? >= now,
                    })
                })
                .collect()
        })
    }

    pub fn forget(db: &Database, prefix: &str, idle_ms: i64) -> Result<u64> {
        db.write(|conn| {
            prepare(conn)?;
            let now = now_ms(conn)?;
            conn.execute(
                "DELETE FROM claims WHERE SUBSTR(name, 1, LENGTH(?1)) = ?1 AND until < ?2",
                args![prefix, now - idle_ms],
            )
        })
    }
}
