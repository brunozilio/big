use std::collections::HashSet;

use database::{Conn, Dialect, Row, args};

use super::{Shared, done, once};
use crate::data_root::DataRoot;
use crate::db::Db;

const NAME: &str = "app.db";

struct Table {
    columns: Vec<String>,
    rows: Vec<Row>,
}

fn columns(conn: &mut dyn Conn, table: &str) -> database::Result<Vec<String>> {
    match conn.dialect() {
        Dialect::Sqlite => {
            conn.query(&format!("PRAGMA table_info(\"{table}\")"), &[])?.iter().map(|row| row.get(1)).collect()
        }
        Dialect::Postgres => conn.all(
            "SELECT column_name FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = ?1",
            args![table],
        ),
    }
}

fn read(source: &Db, shared: &Shared, table: &str) -> Result<Table, String> {
    let failed = |error: crate::db::Error| error.to_string();
    let there = shared.db.read(|conn| columns(conn, table)).map_err(failed)?;
    let read = source.read(|conn| {
        let columns: Vec<String> = columns(conn, table)?.into_iter().filter(|name| there.contains(name)).collect();
        let listed = columns.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ");
        let rows = conn.query(&format!("SELECT {listed} FROM \"{table}\""), &[])?;
        Ok(Table { columns, rows })
    });
    read.map_err(failed)
}

impl Table {
    fn insert(&self, table: &str) -> String {
        let listed = self.columns.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ");
        let slots = (1..=self.columns.len()).map(|at| format!("?{at}")).collect::<Vec<_>>().join(", ");
        format!("INSERT INTO \"{table}\" ({listed}) VALUES ({slots}) ON CONFLICT DO NOTHING")
    }

    fn project(&self, row: &Row) -> database::Result<String> {
        let at = self.columns.iter().position(|name| name == "project");
        row.get(at.ok_or_else(|| database::Error::decode("no project column"))?)
    }
}

pub(super) fn catalog_and_memories(root: &DataRoot, shared: &Shared) -> Result<(), String> {
    let kept = root.database().is_some_and(|file| file.is_file());
    if !kept || done(&shared.db, NAME)? {
        return Ok(());
    }
    let (source, degraded) = root.here();
    if let Some(reason) = degraded.reason() {
        return Err(format!("the local database could not be read: {reason}"));
    }
    let Some(source) = source else { return Ok(()) };
    let [sessions, books, memories, undo] = ["sessions", "memory_books", "memories", "memory_undo_points"]
        .map(|table| read(&source, shared, table));
    let (sessions, books, memories, undo) = (sessions?, books?, memories?, undo?);
    once(&shared.db, NAME, |conn| {
        let insert = sessions.insert("sessions");
        for row in &sessions.rows {
            conn.execute(&insert, &row.0)?;
        }
        let mut added = HashSet::new();
        let insert = books.insert("memory_books");
        for row in &books.rows {
            if conn.execute(&insert, &row.0)? > 0 {
                added.insert(books.project(row)?);
            }
        }
        for (table, name) in [(&memories, "memories"), (&undo, "memory_undo_points")] {
            let insert = table.insert(name);
            for row in &table.rows {
                if added.contains(&table.project(row)?) {
                    conn.execute(&insert, &row.0)?;
                }
            }
        }
        Ok(())
    })
}
