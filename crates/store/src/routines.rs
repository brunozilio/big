use database::{Conn, Row, args};
use domain::routine::{Routine, Status};

use crate::log::now;
use crate::{Error, Result, Store};

#[derive(Debug, Clone, PartialEq)]
pub enum Revision {
    Done(Box<Routine>),
    Missing,
    Stale { current: u32 },
    Closed(Status),
}

const COLUMNS: &str = "status, reason, data";

const CURRENT: &str = "version = (SELECT MAX(version) FROM routines AS newest WHERE newest.id = routines.id)";

fn routine_of(row: &Row) -> Result<Routine> {
    let status: String = row.get(0)?;
    let reason: Option<String> = row.get(1)?;
    let data: String = row.get(2)?;
    let mut routine =
        Routine::read(serde_json::from_str(&data)?).map_err(|error| Error::Database(database::Error::decode(error)))?;
    routine.status =
        Status::named(&status).ok_or_else(|| database::Error::decode(format!("unknown status {status}")))?;
    routine.reason = reason;
    Ok(routine)
}

fn inserted(conn: &mut dyn Conn, routine: &Routine) -> Result<()> {
    conn.execute(
        "INSERT INTO routines (id, version, owner, status, reason, data, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        args![
            routine.id,
            routine.version,
            routine.owner,
            routine.status.as_str(),
            routine.reason,
            serde_json::to_string(routine)?,
            routine.at
        ],
    )?;
    Ok(())
}

fn current(conn: &mut dyn Conn, id: &str) -> Result<Option<Routine>> {
    let sql = format!("SELECT {COLUMNS} FROM routines WHERE id = ?1 ORDER BY version DESC LIMIT 1");
    conn.row(&sql, args![id])?.as_ref().map(routine_of).transpose()
}

fn listed(conn: &mut dyn Conn, sql: &str, args: &[database::Value]) -> Result<Vec<Routine>> {
    conn.query(sql, args)?.iter().map(routine_of).collect()
}

fn revised(conn: &mut dyn Conn, expected: u32, next: &Routine) -> Result<Revision> {
    let Some(found) = current(conn, &next.id)? else { return Ok(Revision::Missing) };
    if found.version != expected {
        return Ok(Revision::Stale { current: found.version });
    }
    if found.status == Status::Canceled {
        return Ok(Revision::Closed(found.status));
    }
    conn.execute(
        "UPDATE routines SET status = ?3 WHERE id = ?1 AND version = ?2",
        args![found.id, found.version, Status::Updated.as_str()],
    )?;
    let revised = Routine {
        version: found.version + 1,
        status: Status::Active,
        reason: None,
        owner: found.owner.clone(),
        created: found.created,
        at: now().max(found.at),
        ..next.clone()
    };
    inserted(conn, &revised)?;
    Ok(Revision::Done(Box::new(revised)))
}

impl Store {
    pub fn create_routine(&self, routine: &Routine) -> Result<Routine> {
        let mut first = routine.clone();
        first.version = 1;
        first.status = Status::Active;
        first.reason = None;
        self.write(|conn| inserted(conn, &first))?;
        Ok(first)
    }

    pub fn routine(&self, id: &str) -> Result<Option<Routine>> {
        self.read(|conn| current(conn, id))
    }

    pub fn routine_versions(&self, id: &str) -> Result<Vec<Routine>> {
        let sql = format!("SELECT {COLUMNS} FROM routines WHERE id = ?1 ORDER BY version");
        self.read(|conn| listed(conn, &sql, args![id]))
    }

    pub fn routines(&self) -> Result<Vec<Routine>> {
        let sql = format!("SELECT {COLUMNS} FROM routines WHERE {CURRENT} ORDER BY at, id");
        self.read(|conn| listed(conn, &sql, &[]))
    }

    pub fn routines_of(&self, owner: &str) -> Result<Vec<Routine>> {
        let sql = format!("SELECT {COLUMNS} FROM routines WHERE owner = ?1 AND {CURRENT} ORDER BY at, id");
        self.read(|conn| listed(conn, &sql, args![owner]))
    }

    pub fn active_routines(&self) -> Result<Vec<Routine>> {
        let sql = format!("SELECT {COLUMNS} FROM routines WHERE status = ?1 AND {CURRENT} ORDER BY at, id");
        self.read(|conn| listed(conn, &sql, args![Status::Active.as_str()]))
    }

    pub fn revise_routine(&self, expected: u32, next: &Routine) -> Result<Revision> {
        match self.write(|conn| revised(conn, expected, next)) {
            Err(error) if error.conflict() => Ok(match self.routine(&next.id)? {
                Some(found) => Revision::Stale { current: found.version },
                None => Revision::Missing,
            }),
            other => other,
        }
    }

    pub fn close_routine(&self, id: &str, version: u32, status: Status, reason: Option<&str>) -> Result<bool> {
        self.write(|conn| {
            let changed = conn.execute(
                "UPDATE routines SET status = ?3, reason = ?4 WHERE id = ?1 AND version = ?2 AND status = ?5",
                args![id, version, status.as_str(), reason, Status::Active.as_str()],
            )?;
            Ok(changed == 1)
        })
    }

    pub fn cancel_routine(&self, id: &str) -> Result<Option<Routine>> {
        self.write(|conn| {
            let Some(found) = current(conn, id)? else { return Ok(None) };
            if found.status != Status::Canceled {
                conn.execute(
                    "UPDATE routines SET status = ?3, reason = NULL WHERE id = ?1 AND version = ?2",
                    args![found.id, found.version, Status::Canceled.as_str()],
                )?;
            }
            current(conn, id)
        })
    }
}
