use database::args;
use sha2::{Digest, Sha256};

use crate::{Result, Store};

const OPENED: &str = "INSERT INTO session_exposures (session, at) VALUES (?1, ?2)
    ON CONFLICT (session) DO UPDATE SET at = excluded.at";

fn marked(read: &str) -> String {
    Sha256::digest(read.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Store {
    pub fn open_exposure(&self, session: &str, now: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute(OPENED, args![session, now])?;
            Ok(())
        })
    }

    pub fn exposure(&self, session: &str) -> Result<Option<Vec<String>>> {
        self.read(|conn| {
            let rows = conn.query(
                "SELECT r.read FROM session_exposures e LEFT JOIN session_reads r ON r.session = e.session
                 WHERE e.session = ?1 ORDER BY r.at, r.mark",
                args![session],
            )?;
            if rows.is_empty() {
                return Ok(None);
            }
            let reads: Vec<Option<String>> = rows.iter().map(|row| row.get(0)).collect::<database::Result<_>>()?;
            Ok(Some(reads.into_iter().flatten().collect()))
        })
    }

    pub fn keep_exposure(&self, session: &str, reads: &[String], now: i64) -> Result<()> {
        self.write(|conn| {
            conn.execute(OPENED, args![session, now])?;
            for read in reads {
                conn.execute(
                    "INSERT INTO session_reads (session, mark, read, at) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (session, mark) DO NOTHING",
                    args![session, marked(read), read, now],
                )?;
            }
            Ok(())
        })
    }

    pub fn close_exposure(&self, session: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM session_reads WHERE session = ?1", args![session])?;
            conn.execute("DELETE FROM session_exposures WHERE session = ?1", args![session])?;
            Ok(())
        })
    }

    pub fn forget_exposures(&self, prefix: &str, before: i64) -> Result<u64> {
        self.write(|conn| {
            conn.execute(
                "DELETE FROM session_reads WHERE session IN (SELECT session FROM session_exposures
                 WHERE SUBSTR(session, 1, LENGTH(?1)) = ?1 AND at < ?2)",
                args![prefix, before],
            )?;
            Ok(conn.execute(
                "DELETE FROM session_exposures WHERE SUBSTR(session, 1, LENGTH(?1)) = ?1 AND at < ?2",
                args![prefix, before],
            )?)
        })
    }
}
