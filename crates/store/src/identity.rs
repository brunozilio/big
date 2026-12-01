use database::{Conn, Row, args};
use domain::principal::{Principal, UserId};

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passkey {
    pub id: String,
    pub user: UserId,
    pub public_key: Vec<u8>,
    pub algorithm: i64,
    pub counter: u32,
    pub name: String,
    pub created: i64,
    pub used: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeCheck {
    Matched,
    Wrong,
    Gone,
}

pub(crate) fn principal(row: &Row) -> database::Result<Principal> {
    let email: Option<String> = row.get(1)?;
    Ok(Principal { user: UserId(row.get(0)?), email: email.unwrap_or_default(), name: row.get(2)? })
}

fn passkey(row: &Row) -> database::Result<Passkey> {
    Ok(Passkey {
        id: row.get(0)?,
        user: UserId(row.get(1)?),
        public_key: row.get(2)?,
        algorithm: row.get(3)?,
        counter: u32::try_from(row.get::<i64>(4)?).unwrap_or(u32::MAX),
        name: row.get(5)?,
        created: row.get(6)?,
        used: row.get(7)?,
    })
}

pub(crate) fn ensured(conn: &mut dyn Conn, wanted: &Principal, now: i64) -> database::Result<Principal> {
    conn.execute(
        "INSERT INTO users (id, email, name, created, seen) VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT (email) DO UPDATE SET seen = excluded.seen,
           name = CASE WHEN excluded.name = '' THEN users.name ELSE excluded.name END",
        args![wanted.user.as_str(), wanted.email, wanted.name, now],
    )?;
    let row = conn.row("SELECT id, email, name FROM users WHERE email = ?1", args![wanted.email])?;
    let row = row.ok_or_else(|| database::Error::decode("the user just written is missing"))?;
    let found = principal(&row)?;
    crate::directory_pages::refold_user(conn, found.user.as_str())?;
    Ok(found)
}

const PASSKEY_COLUMNS: &str = "id, \"user\", public_key, algorithm, counter, name, created, used";

impl Store {
    fn principal_where(&self, sql: &str, key: &str) -> Result<Option<Principal>> {
        self.read(|conn| Ok(conn.row(sql, args![key])?.as_ref().map(principal).transpose()?))
    }

    pub fn user_by_email(&self, email: &str) -> Result<Option<Principal>> {
        self.principal_where("SELECT id, email, name FROM users WHERE email = ?1", email)
    }

    pub fn user(&self, id: &UserId) -> Result<Option<Principal>> {
        self.principal_where("SELECT id, email, name FROM users WHERE id = ?1", id.as_str())
    }

    pub fn ensure_user(&self, wanted: &Principal, now: i64) -> Result<Principal> {
        self.write(|conn| Ok(ensured(conn, wanted, now)?))
    }

    pub fn open_session(&self, token: &str, user: &UserId, now: i64, expires: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO auth_sessions (token, \"user\", created, expires) VALUES (?1, ?2, ?3, ?4)",
                args![token, user.as_str(), now, expires],
            )?;
            Ok(())
        })
    }

    pub fn session_user(&self, token: &str, now: i64) -> Result<Option<Principal>> {
        self.read(|conn| {
            let row = conn.row(
                "SELECT u.id, u.email, u.name FROM auth_sessions s JOIN users u ON u.id = s.\"user\"
                 WHERE s.token = ?1 AND s.expires > ?2",
                args![token, now],
            )?;
            Ok(row.as_ref().map(principal).transpose()?)
        })
    }

    pub fn close_sessions_of(&self, user: &UserId) -> Result<usize> {
        let closed = self.write(|conn| {
            conn.execute("DELETE FROM auth_device_requests WHERE \"user\" = ?1", args![user.as_str()])?;
            let devices = conn.execute("DELETE FROM auth_devices WHERE \"user\" = ?1", args![user.as_str()])?;
            let pages = conn.execute("DELETE FROM auth_sessions WHERE \"user\" = ?1", args![user.as_str()])?;
            Ok(devices + pages)
        })?;
        Ok(usize::try_from(closed).unwrap_or(usize::MAX))
    }

    pub fn close_session(&self, token: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM auth_sessions WHERE token = ?1", args![token])?;
            Ok(())
        })
    }

    pub fn forget_expired(&self, now: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM auth_sessions WHERE expires <= ?1", args![now])?;
            conn.execute("DELETE FROM auth_devices WHERE expires <= ?1", args![now])?;
            conn.execute("DELETE FROM auth_device_requests WHERE expires <= ?1", args![now])?;
            conn.execute("DELETE FROM auth_codes WHERE expires <= ?1", args![now])?;
            conn.execute("DELETE FROM auth_challenges WHERE expires <= ?1", args![now])?;
            Ok(())
        })
    }

    pub fn put_code(&self, email: &str, code: &str, expires: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO auth_codes (email, code, expires, attempts) VALUES (?1, ?2, ?3, 0)
                 ON CONFLICT (email) DO UPDATE SET code = excluded.code, expires = excluded.expires, attempts = 0",
                args![email, code, expires],
            )?;
            Ok(())
        })
    }

    pub fn put_code_unless_recent(&self, email: &str, code: &str, expires: i64, recent: i64) -> Result<bool> {
        let put = self.write(|conn| {
            Ok(conn.execute(
                "INSERT INTO auth_codes (email, code, expires, attempts) VALUES (?1, ?2, ?3, 0)
                 ON CONFLICT (email) DO UPDATE SET code = excluded.code, expires = excluded.expires, attempts = 0
                 WHERE auth_codes.expires <= ?4",
                args![email, code, expires, recent],
            )?)
        })?;
        Ok(put > 0)
    }

    pub fn code_expires(&self, email: &str) -> Result<Option<i64>> {
        self.read(|conn| Ok(conn.one("SELECT expires FROM auth_codes WHERE email = ?1", args![email])?))
    }

    pub fn check_code(&self, email: &str, code: &str, now: i64, most_attempts: i64) -> Result<CodeCheck> {
        self.write(|conn| {
            let tried: Option<String> = conn.one(
                "UPDATE auth_codes SET attempts = attempts + 1
                 WHERE email = ?1 AND expires > ?2 AND attempts < ?3 RETURNING code",
                args![email, now, most_attempts],
            )?;
            let Some(wanted) = tried else { return Ok(CodeCheck::Gone) };
            if wanted != code {
                return Ok(CodeCheck::Wrong);
            }
            let used = conn.execute("DELETE FROM auth_codes WHERE email = ?1 AND code = ?2", args![email, code])?;
            Ok(if used > 0 { CodeCheck::Matched } else { CodeCheck::Gone })
        })
    }

    pub fn put_challenge(&self, id: &str, kind: &str, data: &str, expires: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO auth_challenges (id, kind, data, expires) VALUES (?1, ?2, ?3, ?4)",
                args![id, kind, data, expires],
            )?;
            Ok(())
        })
    }

    pub fn take_challenge(&self, id: &str, kind: &str, now: i64) -> Result<Option<String>> {
        self.write(|conn| {
            let taken =
                conn.row("DELETE FROM auth_challenges WHERE id = ?1 RETURNING data, kind, expires", args![id])?;
            let Some(taken) = taken else { return Ok(None) };
            let fits = taken.get::<String>(1)? == kind && taken.get::<i64>(2)? > now;
            Ok(if fits { Some(taken.get(0)?) } else { None })
        })
    }

    pub fn add_passkey(&self, key: &Passkey) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO passkeys (id, \"user\", public_key, algorithm, counter, name, created, used)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                args![
                    key.id,
                    key.user.as_str(),
                    key.public_key,
                    key.algorithm,
                    i64::from(key.counter),
                    key.name,
                    key.created,
                    key.used
                ],
            )?;
            Ok(())
        })
    }

    pub fn passkey(&self, id: &str) -> Result<Option<Passkey>> {
        let sql = format!("SELECT {PASSKEY_COLUMNS} FROM passkeys WHERE id = ?1");
        self.read(|conn| Ok(conn.row(&sql, args![id])?.as_ref().map(passkey).transpose()?))
    }

    pub fn passkeys(&self, user: &UserId) -> Result<Vec<Passkey>> {
        let sql = format!("SELECT {PASSKEY_COLUMNS} FROM passkeys WHERE \"user\" = ?1 ORDER BY created");
        self.read(|conn| {
            Ok(conn.query(&sql, args![user.as_str()])?.iter().map(passkey).collect::<database::Result<_>>()?)
        })
    }

    pub fn used_passkey(&self, id: &str, counter: u32, now: i64) -> Result<bool> {
        let used = self.write(|conn| {
            Ok(conn.execute(
                "UPDATE passkeys SET counter = ?2, used = ?3
                 WHERE id = ?1 AND (counter < ?2 OR (counter = 0 AND ?2 = 0))",
                args![id, i64::from(counter), now],
            )?)
        })?;
        Ok(used > 0)
    }

    pub fn remove_passkey(&self, user: &UserId, id: &str) -> Result<bool> {
        let removed = self.write(|conn| {
            Ok(conn.execute("DELETE FROM passkeys WHERE id = ?1 AND \"user\" = ?2", args![id, user.as_str()])?)
        })?;
        Ok(removed > 0)
    }
}
