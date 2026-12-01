use database::args;
use domain::principal::{Principal, UserId};

use crate::{Result, Store};

pub(crate) fn email_or_none(email: &str) -> Option<&str> {
    Some(email.trim()).filter(|email| !email.is_empty())
}

impl Store {
    pub fn add_person(&self, wanted: &Principal, now: i64) -> Result<bool> {
        if let Some(email) = email_or_none(&wanted.email)
            && self.user_by_email(email)?.is_some()
        {
            return Ok(false);
        }
        self.add_user(wanted, now)
    }

    pub fn edit_person(&self, user: &UserId, name: &str, email: &str) -> Result<bool> {
        let email = email_or_none(email);
        self.write(|conn| {
            if let Some(email) = email {
                let taken: Option<String> =
                    conn.one("SELECT id FROM users WHERE email = ?1 AND id <> ?2", args![email, user.as_str()])?;
                if taken.is_some() {
                    return Ok(false);
                }
            }
            conn.execute("UPDATE users SET name = ?2, email = ?3 WHERE id = ?1", args![user.as_str(), name, email])?;
            crate::directory_pages::refold_user(conn, user.as_str())?;
            Ok(true)
        })
    }

    pub fn remove_person(&self, user: &UserId) -> Result<()> {
        self.write(|conn| {
            for table in ["group_members", "auth_sessions", "auth_devices", "auth_device_requests", "passwords", "passkeys", "user_roles"] {
                conn.execute(&format!("DELETE FROM {table} WHERE \"user\" = ?1"), args![user.as_str()])?;
            }
            for table in ["browser_devices", "git_lends"] {
                conn.execute(&format!("DELETE FROM {table} WHERE owner = ?1"), args![user.as_str()])?;
            }
            crate::directory_pages::forget_person(conn, user.as_str())?;
            conn.execute("DELETE FROM users WHERE id = ?1", args![user.as_str()])?;
            Ok(())
        })
    }

    pub fn is_external(&self, user: &UserId) -> Result<bool> {
        let found: Option<i64> =
            self.read(|conn| Ok(conn.one("SELECT external FROM users WHERE id = ?1", args![user.as_str()])?))?;
        Ok(found == Some(1))
    }

    pub fn mark_external(&self, user: &UserId) -> Result<()> {
        self.write(|conn| {
            conn.execute("UPDATE users SET external = 1 WHERE id = ?1", args![user.as_str()])?;
            Ok(())
        })
    }
}
