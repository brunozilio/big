use database::{Row, args};
use serde::Serialize;

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayDevice {
    pub device: String,
    pub owner: String,
    pub kind: String,
    pub name: String,
    pub created: i64,
}

const COLUMNS: &str = "device, owner, kind, name, created";

fn device(row: &Row) -> database::Result<RelayDevice> {
    Ok(RelayDevice {
        device: row.get(0)?,
        owner: row.get(1)?,
        kind: row.get(2)?,
        name: row.get(3)?,
        created: row.get(4)?,
    })
}

impl Store {
    pub fn add_relay_device(&self, token: &str, device: &RelayDevice) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "DELETE FROM relay_devices WHERE device = ?1 AND owner = ?2",
                args![device.device, device.owner],
            )?;
            conn.execute(
                "INSERT INTO relay_devices (token, device, owner, kind, name, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                args![token, device.device, device.owner, device.kind, device.name, device.created],
            )?;
            Ok(())
        })
    }

    pub fn relay_device(&self, token: &str) -> Result<Option<RelayDevice>> {
        self.read(|conn| {
            let row = conn.row(&format!("SELECT {COLUMNS} FROM relay_devices WHERE token = ?1"), args![token])?;
            Ok(row.as_ref().map(device).transpose()?)
        })
    }

    pub fn relay_devices_of(&self, owner: &str) -> Result<Vec<RelayDevice>> {
        self.read(|conn| {
            let rows = conn.query(
                &format!("SELECT {COLUMNS} FROM relay_devices WHERE owner = ?1 ORDER BY created DESC"),
                args![owner],
            )?;
            Ok(rows.iter().map(device).collect::<database::Result<_>>()?)
        })
    }

    pub fn forget_relay_device(&self, owner: &str, device: &str) -> Result<bool> {
        let removed = self.write(|conn| {
            Ok(conn.execute("DELETE FROM relay_devices WHERE owner = ?1 AND device = ?2", args![owner, device])?)
        })?;
        Ok(removed > 0)
    }
}
