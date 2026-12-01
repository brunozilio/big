use database::{Conn, args};
use domain::principal::{Principal, UserId};

use crate::preferences::Preferences;
use crate::{Result, Store};

fn put_password(conn: &mut dyn Conn, user: &UserId, hash: &str, now: i64) -> database::Result<()> {
    conn.execute(
        "INSERT INTO passwords (\"user\", hash, changed) VALUES (?1, ?2, ?3)
         ON CONFLICT (\"user\") DO UPDATE SET hash = excluded.hash, changed = excluded.changed",
        args![user.as_str(), hash, now],
    )?;
    Ok(())
}

fn has_password(conn: &mut dyn Conn, login: &str) -> database::Result<bool> {
    let found: Option<String> = conn.one(
        "SELECT p.hash FROM users u JOIN passwords p ON p.\"user\" = u.id WHERE u.email = ?1",
        args![login],
    )?;
    Ok(found.is_some())
}

#[derive(Debug, Clone, Copy)]
pub struct FirstAdmin<'a> {
    pub key: &'a str,
    pub configured: &'a [String],
    pub wanted: &'a Principal,
    pub hash: &'a str,
    pub now: i64,
}

impl Store {
    pub fn add_user(&self, wanted: &Principal, now: i64) -> Result<bool> {
        let added = self.write(|conn| {
            let added = conn.execute(
                "INSERT INTO users (id, email, name, created, seen) VALUES (?1, ?2, ?3, ?4, ?4) ON CONFLICT DO NOTHING",
                args![wanted.user.as_str(), crate::people::email_or_none(&wanted.email), wanted.name, now],
            )?;
            crate::directory_pages::refold_user(conn, wanted.user.as_str())?;
            Ok(added)
        })?;
        Ok(added > 0)
    }

    pub fn set_password(&self, user: &UserId, hash: &str, now: i64) -> Result<()> {
        self.write(|conn| Ok(put_password(conn, user, hash, now)?))
    }

    pub fn any_has_password(&self, logins: &[String]) -> Result<bool> {
        self.read(|conn| {
            for login in logins {
                if has_password(conn, login)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn claim_first_admin(&self, first: FirstAdmin<'_>) -> Result<Option<Principal>> {
        self.write(|conn| {
            let kept = Preferences::over(conn).get(first.key)?;
            let mut claimed: Vec<String> = kept.map(serde_json::from_value).transpose()?.unwrap_or_default();
            for login in first.configured.iter().chain(&claimed) {
                if has_password(conn, login)? {
                    return Ok(None);
                }
            }
            let person = crate::identity::ensured(conn, first.wanted, first.now)?;
            put_password(conn, &person.user, first.hash, first.now)?;
            if !claimed.contains(&person.email) {
                claimed.push(person.email.clone());
            }
            Preferences::over(conn).set(first.key, &serde_json::to_value(&claimed)?)?;
            Ok(Some(person))
        })
    }

    pub fn password_of(&self, user: &UserId) -> Result<Option<String>> {
        self.read(|conn| Ok(conn.one("SELECT hash FROM passwords WHERE \"user\" = ?1", args![user.as_str()])?))
    }

    pub fn login_locked(&self, login: &str, now: i64) -> Result<bool> {
        let until: Option<i64> =
            self.read(|conn| Ok(conn.one("SELECT locked_until FROM login_failures WHERE login = ?1", args![login])?))?;
        Ok(until.is_some_and(|until| until > now))
    }

    pub fn try_login(&self, login: &str, now: i64, most: i64, lock_seconds: i64) -> Result<bool> {
        let (first, until) = if most <= 1 { (0, now + lock_seconds) } else { (1, 0) };
        let tried = self.write(|conn| {
            Ok(conn.execute(
                "INSERT INTO login_failures (login, failures, locked_until) VALUES (?1, ?2, ?3)
                 ON CONFLICT (login) DO UPDATE SET
                   failures = CASE WHEN login_failures.failures + 1 >= ?5 THEN 0 ELSE login_failures.failures + 1 END,
                   locked_until = CASE WHEN login_failures.failures + 1 >= ?5 THEN CAST(?6 AS BIGINT) ELSE 0 END
                 WHERE login_failures.locked_until <= ?4",
                args![login, first, until, now, most, now + lock_seconds],
            )?)
        })?;
        Ok(tried > 0)
    }

    pub fn login_succeeded(&self, login: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM login_failures WHERE login = ?1", args![login])?;
            Ok(())
        })
    }
}
