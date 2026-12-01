use crate::{Conn, Database, Dialect, Error, MIGRATING, Result, args, schema_for_postgres};

const ADDING: [&str; 2] = ["CREATE TABLE ", "CREATE INDEX "];

#[derive(Debug, Clone, Copy)]
pub struct Steps<'a> {
    pub all: &'a [&'a str],
    pub readable_from: usize,
}

impl<'a> Steps<'a> {
    pub fn strict(all: &'a [&'a str]) -> Self {
        Self { all, readable_from: all.len() }
    }

    pub fn declared_right(&self) -> bool {
        self.readable_from <= self.all.len() && self.all.iter().skip(self.readable_from).all(|step| only_adds(step))
    }
}

fn adds(statement: &str) -> bool {
    let words = statement.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_uppercase();
    if ADDING.iter().any(|start| words.starts_with(start)) {
        return true;
    }
    let column = words.starts_with("ALTER TABLE ") && words.contains(" ADD COLUMN ");
    let safe = !words.contains(" NOT NULL") || words.contains(" DEFAULT ");
    column && safe && !words.contains(" UNIQUE") && !words.contains(" REFERENCES ")
}

pub fn only_adds(step: &str) -> bool {
    step.split(';').map(str::trim).filter(|statement| !statement.is_empty()).all(adds)
}

fn has_least(conn: &mut dyn Conn, table: &str) -> Result<bool> {
    let sql = match conn.dialect() {
        Dialect::Sqlite => "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = 'least'",
        Dialect::Postgres => {
            "SELECT COUNT(*) FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = ?1 AND column_name = 'least'"
        }
    };
    Ok(conn.one::<i64>(sql, args![table])?.unwrap_or(0) > 0)
}

pub fn least(conn: &mut dyn Conn, table: &str) -> Result<Option<usize>> {
    if !has_least(conn, table)? {
        return Ok(None);
    }
    let kept: Option<i64> = conn.one::<Option<i64>>(&format!("SELECT CASE WHEN COUNT(*) = COUNT(least) THEN MAX(least) END FROM {table}"), &[])?.flatten();
    Ok(kept.and_then(|least| usize::try_from(least).ok()))
}

pub fn counted(conn: &mut dyn Conn, table: &str) -> Result<usize> {
    let found: i64 = conn.one(&format!("SELECT COUNT(*) FROM {table}"), &[])?.unwrap_or(0);
    Ok(usize::try_from(found).unwrap_or(usize::MAX))
}

pub fn run(conn: &mut dyn Conn, table: &str, steps: Steps<'_>) -> Result<usize> {
    conn.batch(&format!("CREATE TABLE IF NOT EXISTS {table} (version BIGINT NOT NULL)"))?;
    let done = counted(conn, table)?;
    if done > steps.all.len() {
        return Ok(done);
    }
    for (version, step) in steps.all.iter().enumerate().skip(done) {
        let text = match conn.dialect() {
            Dialect::Sqlite => (*step).to_owned(),
            Dialect::Postgres => schema_for_postgres(step),
        };
        conn.batch(&text)?;
        conn.execute(&format!("INSERT INTO {table} (version) VALUES (?1)"), args![version + 1])?;
    }
    if !has_least(conn, table)? {
        conn.batch(&format!("ALTER TABLE {table} ADD COLUMN least BIGINT"))?;
    }
    if least(conn, table)? != Some(steps.readable_from) {
        conn.execute(&format!("UPDATE {table} SET least = ?1"), args![steps.readable_from])?;
    }
    Ok(done)
}

impl Database {
    pub fn migrate(&self, table: &str, migrations: &[&str]) -> Result<usize> {
        self.migrate_steps(table, Steps::strict(migrations))
    }

    pub fn migrate_steps(&self, table: &str, steps: Steps<'_>) -> Result<usize> {
        self.write(|conn| {
            if conn.dialect() == Dialect::Postgres {
                conn.batch(&format!("SET LOCAL statement_timeout = 0; SET LOCAL lock_timeout = 0; SELECT pg_advisory_xact_lock({MIGRATING}, hashtext(current_schema()))"))?;
            }
            let done = run(conn, table, steps)?;
            let known = steps.all.len();
            if done > known && least(conn, table)?.is_none_or(|least| least > known) {
                return Err(Error::Setup(format!(
                    "the database was written by a newer version ({done} steps in {table}, this one knows {known})"
                )));
            }
            Ok(done)
        })
    }
}
