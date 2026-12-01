use database::{Row, args};
use domain::principal::{Principal, UserId};
use serde::Serialize;

use crate::identity::principal;
use crate::{Result, Store};

const WAITING: &str = "waiting";
const APPROVED: &str = "approved";
const DENIED: &str = "denied";
const DEVICE_COLUMNS: &str = "id, kind, name, created, used, expires";
const REQUEST_COLUMNS: &str = "kind, name, state, created, expires";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthDevice {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub created: i64,
    pub used: i64,
    pub expires: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAsked<'a> {
    pub secret: &'a str,
    pub code: Option<&'a str>,
    pub kind: &'a str,
    pub name: &'a str,
    pub approved_by: Option<&'a UserId>,
    pub created: i64,
    pub expires: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceRequest {
    pub kind: String,
    pub name: String,
    pub state: String,
    pub created: i64,
    pub expires: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceOpened<'a> {
    pub id: &'a str,
    pub token: &'a str,
    pub name: Option<&'a str>,
    pub now: i64,
    pub expires: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceExchange {
    Waiting,
    Denied,
    Gone,
    Opened(UserId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceUser {
    pub id: String,
    pub person: Principal,
    pub used: i64,
}

fn device(row: &Row) -> database::Result<AuthDevice> {
    Ok(AuthDevice {
        id: row.get(0)?,
        kind: row.get(1)?,
        name: row.get(2)?,
        created: row.get(3)?,
        used: row.get(4)?,
        expires: row.get(5)?,
    })
}

fn request(row: &Row) -> database::Result<DeviceRequest> {
    Ok(DeviceRequest {
        kind: row.get(0)?,
        name: row.get(1)?,
        state: row.get(2)?,
        created: row.get(3)?,
        expires: row.get(4)?,
    })
}

impl Store {
    pub fn ask_device(&self, asked: &DeviceAsked<'_>) -> Result<()> {
        self.ask_device_within(asked, i64::MAX).map(drop)
    }

    pub fn ask_device_within(&self, asked: &DeviceAsked<'_>, most: i64) -> Result<bool> {
        let state = if asked.approved_by.is_some() { APPROVED } else { WAITING };
        let user = asked.approved_by.map(UserId::as_str);
        self.write(|conn| {
            conn.execute("DELETE FROM auth_device_requests WHERE expires <= ?1", args![asked.created])?;
            let waiting: i64 = conn.one("SELECT COUNT(*) FROM auth_device_requests", &[])?.unwrap_or(0);
            if waiting >= most {
                return Ok(false);
            }
            conn.execute(
                "INSERT INTO auth_device_requests (secret, code, kind, name, state, \"user\", created, expires)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                args![asked.secret, asked.code, asked.kind, asked.name, state, user, asked.created, asked.expires],
            )?;
            Ok(true)
        })
    }

    pub fn forget_device_requests(&self, user: &UserId, kind: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "DELETE FROM auth_device_requests WHERE \"user\" = ?1 AND kind = ?2",
                args![user.as_str(), kind],
            )?;
            Ok(())
        })
    }

    pub fn device_request(&self, code: &str, now: i64) -> Result<Option<DeviceRequest>> {
        self.read(|conn| {
            let sql = format!("SELECT {REQUEST_COLUMNS} FROM auth_device_requests WHERE code = ?1 AND expires > ?2");
            Ok(conn.row(&sql, args![code, now])?.as_ref().map(request).transpose()?)
        })
    }

    pub fn decide_device(&self, code: &str, user: &UserId, approve: bool, now: i64) -> Result<bool> {
        let state = if approve { APPROVED } else { DENIED };
        let decided = self.write(|conn| {
            Ok(conn.execute(
                "UPDATE auth_device_requests SET state = ?3, \"user\" = ?4
                 WHERE code = ?1 AND expires > ?2 AND state = ?5",
                args![code, now, state, user.as_str(), WAITING],
            )?)
        })?;
        Ok(decided > 0)
    }

    pub fn open_device(&self, secret: &str, opened: &DeviceOpened<'_>) -> Result<DeviceExchange> {
        self.write(|conn| {
            let found = conn.row(
                "SELECT state, \"user\", kind, name FROM auth_device_requests WHERE secret = ?1 AND expires > ?2",
                args![secret, opened.now],
            )?;
            let Some(row) = found else { return Ok(DeviceExchange::Gone) };
            let state: String = row.get(0)?;
            if state == WAITING {
                return Ok(DeviceExchange::Waiting);
            }
            let taken = conn.execute("DELETE FROM auth_device_requests WHERE secret = ?1", args![secret])?;
            let (user, kind, name): (Option<String>, String, String) = (row.get(1)?, row.get(2)?, row.get(3)?);
            let user = match user {
                Some(user) if taken > 0 && state == APPROVED => user,
                _ if state == DENIED => return Ok(DeviceExchange::Denied),
                _ => return Ok(DeviceExchange::Gone),
            };
            let name = opened.name.map_or(name, str::to_owned);
            conn.execute(
                "INSERT INTO auth_devices (id, token, \"user\", kind, name, created, used, expires)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
                args![opened.id, opened.token, user, kind, name, opened.now, opened.expires],
            )?;
            Ok(DeviceExchange::Opened(UserId(user)))
        })
    }

    pub fn device_user(&self, token: &str, now: i64) -> Result<Option<DeviceUser>> {
        self.read(|conn| {
            let row = conn.row(
                "SELECT u.id, u.email, u.name, d.id, d.used FROM auth_devices d JOIN users u ON u.id = d.\"user\"
                 WHERE d.token = ?1 AND d.expires > ?2",
                args![token, now],
            )?;
            let Some(row) = row else { return Ok(None) };
            Ok(Some(DeviceUser { person: principal(&row)?, id: row.get(3)?, used: row.get(4)? }))
        })
    }

    pub fn touch_device(&self, id: &str, now: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute("UPDATE auth_devices SET used = ?2 WHERE id = ?1", args![id, now])?;
            Ok(())
        })
    }

    pub fn devices_of(&self, user: &UserId, now: i64) -> Result<Vec<AuthDevice>> {
        self.read(|conn| {
            let rows = conn.query(
                &format!(
                    "SELECT {DEVICE_COLUMNS} FROM auth_devices WHERE \"user\" = ?1 AND expires > ?2 ORDER BY used DESC, id"
                ),
                args![user.as_str(), now],
            )?;
            Ok(rows.iter().map(device).collect::<database::Result<_>>()?)
        })
    }

    pub fn close_device(&self, user: &UserId, id: &str) -> Result<bool> {
        let closed = self.write(|conn| {
            Ok(conn.execute("DELETE FROM auth_devices WHERE \"user\" = ?1 AND id = ?2", args![user.as_str(), id])?)
        })?;
        Ok(closed > 0)
    }

    pub fn close_device_token(&self, token: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM auth_devices WHERE token = ?1", args![token])?;
            Ok(())
        })
    }
}
