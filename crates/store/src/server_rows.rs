use database::{Claim, Conn, args, now_ms};

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerRow {
    pub id: String,
    pub holder: String,
    pub body: String,
}

fn kept(row: &database::Row) -> database::Result<ServerRow> {
    Ok(ServerRow { id: row.get(0)?, holder: row.get(1)?, body: row.get(2)? })
}

fn put(conn: &mut dyn Conn, kind: &str, row: &ServerRow, milliseconds: i64) -> database::Result<()> {
    let now = now_ms(conn)?;
    conn.execute(
        "INSERT INTO server_rows (kind, id, holder, body, until) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (kind, id) DO UPDATE SET holder = excluded.holder, body = excluded.body, until = excluded.until",
        args![kind, row.id, row.holder, row.body, now + milliseconds],
    )?;
    Ok(())
}

impl Store {
    pub fn put_server_row(&self, kind: &str, row: &ServerRow, milliseconds: i64) -> Result<()> {
        Ok(self.database.transact(|conn| put(conn, kind, row, milliseconds))?)
    }

    pub fn put_server_row_longer(&self, kind: &str, row: &ServerRow, milliseconds: i64) -> Result<()> {
        let put = self.database.transact(|conn| {
            let now = now_ms(conn)?;
            conn.execute(
                "INSERT INTO server_rows (kind, id, holder, body, until) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (kind, id) DO UPDATE SET holder = excluded.holder, body = excluded.body,
                 until = excluded.until WHERE server_rows.until < excluded.until",
                args![kind, row.id, row.holder, row.body, now + milliseconds],
            )
        });
        put.map(|_| ()).map_err(Into::into)
    }

    pub fn put_server_row_under(
        &self,
        claim: &Claim,
        kind: &str,
        row: &ServerRow,
        milliseconds: i64,
    ) -> Result<bool> {
        let put = self.database.write(|conn| {
            if !claim.stands(conn)? {
                return Ok(false);
            }
            put(conn, kind, row, milliseconds)?;
            Ok(true)
        });
        Ok(put?)
    }

    pub fn server_row(&self, kind: &str, id: &str) -> Result<Option<ServerRow>> {
        let found = self.database.read(|conn| {
            let now = now_ms(conn)?;
            let sql = "SELECT id, holder, body FROM server_rows WHERE kind = ?1 AND id = ?2 AND until >= ?3";
            conn.row(sql, args![kind, id, now])?.as_ref().map(kept).transpose()
        });
        Ok(found?)
    }

    pub fn server_row_left(&self, kind: &str, id: &str) -> Result<Option<i64>> {
        let left = self.database.read(|conn| {
            let now = now_ms(conn)?;
            let sql = "SELECT until FROM server_rows WHERE kind = ?1 AND id = ?2 AND until > ?3";
            Ok(conn.one::<i64>(sql, args![kind, id, now])?.map(|until| until - now))
        });
        Ok(left?)
    }

    pub fn server_rows(&self, kind: &str) -> Result<Vec<ServerRow>> {
        let found = self.database.read(|conn| {
            let now = now_ms(conn)?;
            let sql = "SELECT id, holder, body FROM server_rows WHERE kind = ?1 AND until >= ?2 ORDER BY id";
            conn.query(sql, args![kind, now])?.iter().map(kept).collect::<database::Result<Vec<ServerRow>>>()
        });
        Ok(found?)
    }

    pub fn server_rows_starting(&self, kind: &str, start: &str) -> Result<Vec<ServerRow>> {
        let found = self.database.read(|conn| {
            let now = now_ms(conn)?;
            let sql = "SELECT id, holder, body FROM server_rows WHERE kind = ?1 AND until >= ?2
                AND SUBSTR(id, 1, LENGTH(?3)) = ?3 ORDER BY id";
            conn.query(sql, args![kind, now, start])?.iter().map(kept).collect::<database::Result<Vec<ServerRow>>>()
        });
        Ok(found?)
    }

    pub fn take_server_row(&self, kind: &str, id: &str) -> Result<Option<String>> {
        let taken = self.database.transact(|conn| {
            let now = now_ms(conn)?;
            let sql = "DELETE FROM server_rows WHERE kind = ?1 AND id = ?2 AND until >= ?3 RETURNING body";
            conn.one(sql, args![kind, id, now])
        });
        Ok(taken?)
    }

    pub fn remove_server_row(&self, kind: &str, id: &str, holder: &str) -> Result<()> {
        let removed = self.database.transact(|conn| {
            let sql = "DELETE FROM server_rows WHERE kind = ?1 AND id = ?2 AND holder = ?3";
            conn.execute(sql, args![kind, id, holder])
        });
        removed.map(|_| ()).map_err(Into::into)
    }

    pub fn renew_server_rows(&self, holder: &str, milliseconds: i64) -> Result<()> {
        let renewed = self.database.transact(|conn| {
            let now = now_ms(conn)?;
            conn.execute(
                "UPDATE server_rows SET until = ?2 WHERE holder = ?1 AND until >= ?3 AND until < ?2",
                args![holder, now + milliseconds, now],
            )
        });
        renewed.map(|_| ()).map_err(Into::into)
    }

    pub fn remove_server_rows_of(&self, holder: &str) -> Result<()> {
        let removed =
            self.database.transact(|conn| conn.execute("DELETE FROM server_rows WHERE holder = ?1", args![holder]));
        removed.map(|_| ()).map_err(Into::into)
    }

    pub fn forget_server_rows(&self) -> Result<u64> {
        let forgotten = self.database.transact(|conn| {
            let now = now_ms(conn)?;
            conn.execute("DELETE FROM server_rows WHERE until < ?1", args![now])
        });
        Ok(forgotten?)
    }

    pub fn release_claims_of(&self, holder: &str) -> Result<()> {
        for claim in Claim::renew_all(&self.database, holder, 0)? {
            claim.release(&self.database)?;
        }
        Ok(())
    }

    pub fn working_here(&self) -> Result<usize> {
        let counted = self.database.read(|conn| {
            let now = now_ms(conn)?;
            let sql = "SELECT COUNT(*) FROM claims WHERE holder = ?1 AND until >= ?2 AND SUBSTR(name, 1, 5) = 'work/'";
            conn.one::<i64>(sql, args![self.node(), now])
        });
        Ok(usize::try_from(counted?.unwrap_or(0)).unwrap_or(0))
    }

    pub fn holder_of(&self, name: &str) -> Result<Option<String>> {
        Ok(self.database.read(|conn| Claim::holder_of(conn, name))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, holder: &str, body: &str) -> ServerRow {
        ServerRow { id: id.into(), holder: holder.into(), body: body.into() }
    }

    #[test]
    fn a_row_lives_for_its_time_is_taken_once_and_is_renewed_with_its_holder() {
        let store = Store::in_memory(0).expect("store");
        store.put_server_row("code", &row("a", "", "ana"), 60_000).expect("put");
        assert_eq!(store.take_server_row("other", "a").ok().flatten(), None);
        assert_eq!(store.take_server_row("code", "a").ok().flatten(), Some("ana".to_owned()));
        assert_eq!(store.take_server_row("code", "a").ok().flatten(), None);
        store.put_server_row("link", &row("d", "one", "x"), 60).expect("put");
        store.renew_server_rows("one", 60_000).expect("renewed");
        std::thread::sleep(std::time::Duration::from_millis(80));
        assert_eq!(store.server_row("link", "d").ok().flatten(), Some(row("d", "one", "x")));
        store.remove_server_row("link", "d", "two").expect("not its own");
        assert_eq!(store.server_rows("link").expect("rows").len(), 1);
        store.remove_server_rows_of("one").expect("removed");
        assert!(store.server_rows("link").expect("rows").is_empty());
        store.put_server_row("code", &row("late", "", "bia"), -1).expect("put");
        assert_eq!(store.take_server_row("code", "late").ok().flatten(), None, "an expired one is not taken");
        assert_eq!(store.forget_server_rows().ok(), Some(1));
    }

    #[test]
    fn only_the_rows_that_start_as_asked_are_read() {
        let store = Store::in_memory(0).expect("store");
        for id in ["ana s1", "ana s2", "anabel s3", "a_a s4", "bia s5"] {
            store.put_server_row("opened", &row(id, "", id), 60_000).expect("put");
        }
        let ids = |start: &str| -> Vec<String> {
            store.server_rows_starting("opened", start).expect("rows").into_iter().map(|row| row.id).collect()
        };
        assert_eq!(ids("ana "), ["ana s1", "ana s2"]);
        assert_eq!(ids("a_a "), ["a_a s4"], "nothing in the text is a wildcard");
        assert!(ids("% ").is_empty());
    }

    #[test]
    fn a_longer_wait_is_never_shortened_and_a_lapsed_claim_writes_nothing() {
        let store = Store::in_memory(0).expect("store");
        store.put_server_row_longer("wait", &row("c", "", ""), 60_000).expect("put");
        store.put_server_row_longer("wait", &row("c", "", ""), 10).expect("put");
        assert!(store.server_row_left("wait", "c").ok().flatten().is_some_and(|left| left > 50_000));
        let claim = Claim::take(store.database(), "flow:f", "one", 60_000).expect("claim").expect("free");
        assert_eq!(store.put_server_row_under(&claim, "flow", &row("f", "", "1"), 60_000).ok(), Some(true));
        claim.release(store.database()).expect("released");
        assert_eq!(store.put_server_row_under(&claim, "flow", &row("f", "", "2"), 60_000).ok(), Some(false));
        assert_eq!(store.server_row("flow", "f").ok().flatten().map(|kept| kept.body), Some("1".to_owned()));
    }
}
