pub(crate) mod codec;
mod error;
pub(crate) mod imported;
mod schema;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;

use std::fs::OpenOptions;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use database::{Conn, Database, Dialect, Steps};

pub use error::Error;

pub const FILE: &str = "app.db";
pub const WAIT: Duration = Duration::from_secs(10);
const RETRY_EVERY: Duration = Duration::from_millis(10);
const VERSIONS: &str = "schema_version";
const MIGRATING: i64 = 0x6170_705f_6462;

#[derive(Clone)]
pub struct Db {
    kept: Arc<Kept>,
}

struct Kept {
    database: Database,
    place: String,
    wait: Duration,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db").field("place", &self.kept.place).finish_non_exhaustive()
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, Error> {
        Self::opened(path, WAIT, schema::STEPS)
    }

    pub fn in_memory() -> Result<Self, Error> {
        let place = "the database in memory".to_owned();
        let database = Database::sqlite_in_memory().map_err(|source| Error::of(&place, WAIT, source))?;
        Self::ready(Kept { database, place, wait: WAIT }, schema::STEPS)
    }

    pub fn with_database(database: Database) -> Result<Self, Error> {
        Self::given(database, schema::STEPS)
    }

    pub(crate) fn given(database: Database, steps: Steps<'_>) -> Result<Self, Error> {
        let place = match database.dialect() {
            Dialect::Sqlite => "the database",
            Dialect::Postgres => "the PostgreSQL database",
        };
        Self::ready(Kept { database, place: place.to_owned(), wait: WAIT }, steps)
    }

    pub(crate) fn opened(path: &Path, wait: Duration, steps: Steps<'_>) -> Result<Self, Error> {
        let place = path.display().to_string();
        made_private(path).map_err(|source| Error::Io { place: place.clone(), source })?;
        let database = settled(wait, || Database::sqlite(path)).map_err(|source| Error::of(&place, wait, source))?;
        let timed = database.sqlite_connection(|connection| connection.busy_timeout(wait));
        if let Some(Err(source)) = timed {
            return Err(Error::of(&place, wait, source.into()));
        }
        Self::ready(Kept { database, place, wait }, steps)
    }

    fn ready(kept: Kept, steps: Steps<'_>) -> Result<Self, Error> {
        let db = Self { kept: Arc::new(kept) };
        db.migrated(steps)?;
        Ok(db)
    }

    fn migrated(&self, steps: Steps<'_>) -> Result<(), Error> {
        let known = steps.all.len();
        let look = |conn: &mut dyn Conn| {
            let found = database::steps::counted(conn, VERSIONS)?;
            Ok((found, database::steps::least(conn, VERSIONS)?))
        };
        let settled = |(found, least): &(usize, Option<usize>)| *found > known || (*found == known && *least == Some(steps.readable_from));
        let (found, least) = match self.read(look) {
            Ok(seen) if settled(&seen) => seen,
            _ => self.write(|conn| {
                migrate(conn, steps)?;
                look(conn)
            })?,
        };
        if found > known && least.is_none_or(|least| least > known) {
            let count = |steps: usize| i64::try_from(steps).unwrap_or(i64::MAX);
            return Err(Error::Newer { place: self.kept.place.clone(), found: count(found), known: count(known) });
        }
        Ok(())
    }

    pub fn shared(&self) -> bool {
        self.kept.database.shared()
    }

    pub(crate) fn database(&self) -> &Database {
        &self.kept.database
    }

    pub(crate) fn read<R: Send>(
        &self,
        query: impl FnOnce(&mut dyn Conn) -> database::Result<R> + Send,
    ) -> Result<R, Error> {
        let snapshot = self.away(|| self.kept.database.read(|conn| {
            let begin = match conn.dialect() {
                Dialect::Sqlite => "BEGIN",
                Dialect::Postgres => "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY",
            };
            conn.batch(begin)?;
            let answer = query(conn);
            let ended = conn.batch(if answer.is_ok() { "COMMIT" } else { "ROLLBACK" });
            let answer = answer?;
            ended.map(|()| answer)
        }));
        snapshot.map_err(|source| self.error(source))
    }

    pub(crate) fn write<R: Send>(
        &self,
        change: impl FnOnce(&mut dyn Conn) -> database::Result<R> + Send,
    ) -> Result<R, Error> {
        self.away(|| self.kept.database.write(change)).map_err(|source| self.error(source))
    }

    pub(crate) fn transact<R: Send>(
        &self,
        change: impl FnOnce(&mut dyn Conn) -> database::Result<R> + Send,
    ) -> Result<R, Error> {
        self.away(|| self.kept.database.transact(change)).map_err(|source| self.error(source))
    }

    fn away<R>(&self, work: impl FnOnce() -> R) -> R {
        if self.shared() { platform::runtime::off_worker(work) } else { work() }
    }

    fn error(&self, source: database::Error) -> Error {
        Error::of(&self.kept.place, self.kept.wait, source)
    }
}

fn migrate(conn: &mut dyn Conn, steps: Steps<'_>) -> database::Result<()> {
    if conn.dialect() == Dialect::Postgres {
        conn.batch(&format!("SET LOCAL statement_timeout = 0; SET LOCAL lock_timeout = 0; SELECT pg_advisory_xact_lock({MIGRATING})"))?;
    }
    database::steps::run(conn, VERSIONS, steps).map(drop)
}

pub(crate) fn alone(conn: &mut dyn Conn, table: &str) -> database::Result<()> {
    match conn.dialect() {
        Dialect::Sqlite => Ok(()),
        Dialect::Postgres => conn.batch(&format!("LOCK TABLE {table} IN EXCLUSIVE MODE")),
    }
}

fn made_private(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    platform::private_file::open(OpenOptions::new().write(true).create(true).truncate(false), path).map(drop)
}

fn settled<T>(wait: Duration, mut attempt: impl FnMut() -> database::Result<T>) -> database::Result<T> {
    let give_up = Instant::now() + wait;
    loop {
        match attempt() {
            Err(error) if error.busy() && Instant::now() < give_up => std::thread::sleep(RETRY_EVERY),
            settled => return settled,
        }
    }
}
