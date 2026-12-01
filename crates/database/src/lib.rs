mod claim;
mod copy;
mod limits;
mod listen;
mod pool;
mod postgres_db;
mod sql;
mod sqlite_db;
pub mod steps;
mod value;
mod wire;

use std::path::Path;

pub use claim::{Behind, Claim, Held, now_ms};
pub use copy::{Copied, copy_into};
pub use limits::Limits;
pub use listen::{Heard, Listener, tell};
pub use postgres_db::{CONNECTIONS, Password};
use postgres_db::Work;
pub use sql::{for_postgres, schema_for_postgres};
pub use steps::Steps;
pub use value::{FromValue, Param, Row, Value};

const MIGRATING: i32 = 0x6d69_6772;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Postgres(#[from] tokio_postgres::Error),
    #[error("{0}")]
    Decode(String),
    #[error("{0}")]
    Setup(String),
}

impl Error {
    pub fn decode(message: impl Into<String>) -> Self {
        Self::Decode(message.into())
    }

    pub fn busy(&self) -> bool {
        matches!(self, Self::Sqlite(rusqlite::Error::SqliteFailure(failure, _))
            if matches!(failure.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
    }

    pub fn conflict(&self) -> bool {
        match self {
            Self::Sqlite(rusqlite::Error::SqliteFailure(failure, _)) => {
                failure.code == rusqlite::ErrorCode::ConstraintViolation
            }
            Self::Postgres(error) => error.code().is_some_and(|code| code.code().starts_with("23")),
            _ => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

pub trait Conn {
    fn dialect(&self) -> Dialect;
    fn execute(&mut self, sql: &str, args: &[Value]) -> Result<u64>;
    fn query(&mut self, sql: &str, args: &[Value]) -> Result<Vec<Row>>;
    fn batch(&mut self, sql: &str) -> Result<()>;
}

impl dyn Conn + '_ {
    pub fn row(&mut self, sql: &str, args: &[Value]) -> Result<Option<Row>> {
        Ok(self.query(sql, args)?.into_iter().next())
    }

    pub fn one<T: FromValue>(&mut self, sql: &str, args: &[Value]) -> Result<Option<T>> {
        self.row(sql, args)?.map(|row| row.get(0)).transpose()
    }

    pub fn all<T: FromValue>(&mut self, sql: &str, args: &[Value]) -> Result<Vec<T>> {
        self.query(sql, args)?.iter().map(|row| row.get(0)).collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub url: String,
    pub ca_file: String,
}

#[derive(Debug)]
enum Inner {
    Sqlite(sqlite_db::Sqlite),
    Postgres(Box<postgres_db::Postgres>),
}

#[derive(Debug)]
pub struct Database(Inner);

impl Database {
    pub fn sqlite(path: &Path) -> Result<Self> {
        Ok(Self(Inner::Sqlite(sqlite_db::Sqlite::open(path)?)))
    }

    pub fn sqlite_in_memory() -> Result<Self> {
        Ok(Self(Inner::Sqlite(sqlite_db::Sqlite::in_memory()?)))
    }

    pub fn postgres(target: &Target) -> Result<Self> {
        Ok(Self(Inner::Postgres(Box::new(postgres_db::Postgres::connect(target, None, Limits::default())?))))
    }

    pub fn postgres_with_password(target: &Target, password: Password) -> Result<Self> {
        Self::postgres_within(target, Some(password), Limits::default())
    }

    pub fn postgres_within(target: &Target, password: Option<Password>, limits: Limits) -> Result<Self> {
        Ok(Self(Inner::Postgres(Box::new(postgres_db::Postgres::connect(target, password, limits)?))))
    }

    pub fn dialect(&self) -> Dialect {
        match &self.0 {
            Inner::Sqlite(_) => Dialect::Sqlite,
            Inner::Postgres(_) => Dialect::Postgres,
        }
    }

    pub fn sqlite_connection<R>(&self, work: impl FnOnce(&rusqlite::Connection) -> R) -> Option<R> {
        match &self.0 {
            Inner::Sqlite(sqlite) => Some(sqlite.with_raw(work)),
            Inner::Postgres(_) => None,
        }
    }

    pub fn read<R: Send>(&self, work: impl FnOnce(&mut dyn Conn) -> Result<R> + Send) -> Result<R> {
        match &self.0 {
            Inner::Sqlite(sqlite) => sqlite.read(work),
            Inner::Postgres(postgres) => postgres.run(Work::Read, work),
        }
    }

    pub fn write<R: Send>(&self, work: impl FnOnce(&mut dyn Conn) -> Result<R> + Send) -> Result<R> {
        match &self.0 {
            Inner::Sqlite(sqlite) => sqlite.write(work),
            Inner::Postgres(postgres) => postgres.run(Work::Write, work),
        }
    }

    pub fn transact<R: Send>(&self, work: impl FnOnce(&mut dyn Conn) -> Result<R> + Send) -> Result<R> {
        match &self.0 {
            Inner::Sqlite(sqlite) => sqlite.write(work),
            Inner::Postgres(postgres) => postgres.run(Work::Transact, work),
        }
    }

    pub fn scoped(self, scope: &str, connections: usize) -> Self {
        match self.0 {
            Inner::Sqlite(sqlite) => Self(Inner::Sqlite(sqlite)),
            Inner::Postgres(postgres) => Self(Inner::Postgres(Box::new(postgres.scoped(scope, connections)))),
        }
    }

    pub fn shared(&self) -> bool {
        matches!(self.0, Inner::Postgres(_))
    }

    pub fn listen(&self, channel: &str, hear: std::sync::Arc<dyn Fn(Heard) + Send + Sync>) -> Result<Option<Listener>> {
        match &self.0 {
            Inner::Sqlite(_) => Ok(None),
            Inner::Postgres(postgres) => postgres.listen(channel, hear).map(Some),
        }
    }

    pub fn hearing_with(self, other: &Database) -> Self {
        match (self.0, &other.0) {
            (Inner::Postgres(postgres), Inner::Postgres(other)) => {
                Self(Inner::Postgres(Box::new(postgres.hearing_with(other))))
            }
            (kept, _) => Self(kept),
        }
    }

    pub fn connections(&self) -> usize {
        match &self.0 {
            Inner::Sqlite(_) => 0,
            Inner::Postgres(postgres) => postgres.most(),
        }
    }

    pub fn listening(&self) -> usize {
        match &self.0 {
            Inner::Sqlite(_) => 0,
            Inner::Postgres(postgres) => postgres.listening(),
        }
    }
}

pub fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod silence_tests;
#[cfg(test)]
mod tests;
