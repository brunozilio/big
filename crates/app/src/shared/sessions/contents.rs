use database::args;

use crate::db::Db;

pub(crate) trait Contents: Send + Sync {
    fn has(&self, session: &str, digest: &str) -> Result<bool, String>;
    fn keep(&self, session: &str, digest: &str, bytes: &[u8]) -> Result<(), String>;
    fn read(&self, session: &str, digest: &str) -> Result<Vec<u8>, String>;
    fn keep_only(&self, session: &str, digests: &[String]) -> Result<(), String>;
}

pub(crate) struct RowContents {
    db: Db,
}

impl RowContents {
    pub(crate) fn new(db: Db) -> Self {
        Self { db }
    }
}

impl Contents for RowContents {
    fn has(&self, session: &str, digest: &str) -> Result<bool, String> {
        let sql = "SELECT COUNT(*) FROM session_contents WHERE session = ?1 AND digest = ?2";
        let found = self.db.read(|conn| conn.one::<i64>(sql, args![session, digest]));
        Ok(found.map_err(|error| error.to_string())?.unwrap_or(0) > 0)
    }

    fn keep(&self, session: &str, digest: &str, bytes: &[u8]) -> Result<(), String> {
        let sql = "INSERT INTO session_contents (session, digest, body) VALUES (?1, ?2, ?3)
                   ON CONFLICT (session, digest) DO NOTHING";
        let kept = self.db.transact(|conn| conn.execute(sql, args![session, digest, bytes]));
        kept.map(|_| ()).map_err(|error| error.to_string())
    }

    fn read(&self, session: &str, digest: &str) -> Result<Vec<u8>, String> {
        let sql = "SELECT body FROM session_contents WHERE session = ?1 AND digest = ?2";
        let found = self.db.read(|conn| conn.one::<Vec<u8>>(sql, args![session, digest]));
        found
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "a file kept by a checkpoint is no longer there".to_owned())
    }

    fn keep_only(&self, session: &str, digests: &[String]) -> Result<(), String> {
        let cleared = self.db.transact(|conn| {
            let had: Vec<String> =
                conn.all("SELECT digest FROM session_contents WHERE session = ?1", args![session])?;
            for gone in had.iter().filter(|digest| !digests.contains(digest)) {
                conn.execute("DELETE FROM session_contents WHERE session = ?1 AND digest = ?2", args![session, gone])?;
            }
            Ok(())
        });
        cleared.map_err(|error| error.to_string())
    }
}
