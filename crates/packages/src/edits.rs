use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use content::{Edit, Refused, Shelf};
use database::{Conn, args};

use crate::{CHANNEL, Reach};

const VERSIONS: &str = "content_schema";
const ASIDE: &str = ".aside";

const MIGRATIONS: [&str; 2] = ["CREATE TABLE content_edits (
    path TEXT PRIMARY KEY,
    body TEXT,
    revision BIGINT NOT NULL,
    author TEXT NOT NULL,
    changed_at BIGINT NOT NULL
);
CREATE INDEX content_edits_revision ON content_edits (revision);
CREATE TABLE content_history (
    path TEXT NOT NULL,
    revision BIGINT NOT NULL,
    body TEXT,
    author TEXT NOT NULL,
    changed_at BIGINT NOT NULL,
    PRIMARY KEY (path, revision)
);
CREATE TABLE content_head (id BIGINT PRIMARY KEY, revision BIGINT NOT NULL);
CREATE TABLE content_bundles (digest TEXT PRIMARY KEY, modules TEXT NOT NULL);
CREATE TABLE content_pins (
    item TEXT PRIMARY KEY,
    generation TEXT NOT NULL,
    digest TEXT NOT NULL,
    pinned_at BIGINT NOT NULL
);
CREATE INDEX content_pins_digest ON content_pins (digest)",
    "CREATE TABLE content_sessions (
    session TEXT PRIMARY KEY,
    generation TEXT NOT NULL,
    began_at BIGINT NOT NULL
)"];

const STEPS: database::Steps<'static> = database::Steps { all: &MIGRATIONS, readable_from: 2 };

pub(crate) fn prepared(reach: &dyn Reach) -> Result<(), String> {
    reach.database().migrate_steps(VERSIONS, STEPS).map(drop).map_err(|error| error.to_string())
}

#[derive(Debug, Default)]
struct Here {
    head: i64,
    paths: HashMap<String, i64>,
}

struct Row {
    path: String,
    body: Option<String>,
    revision: i64,
}

pub struct Edits {
    reach: Arc<dyn Reach>,
    root: PathBuf,
    here: Mutex<Here>,
    told: Box<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for Edits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Edits").field("root", &self.root).finish_non_exhaustive()
    }
}

fn since(conn: &mut dyn Conn, head: i64) -> database::Result<Vec<Row>> {
    let found = conn.query(
        "SELECT path, body, revision FROM content_edits WHERE revision > ?1 ORDER BY revision",
        args![head],
    )?;
    found.iter().map(|row| Ok(Row { path: row.get(0)?, body: row.get(1)?, revision: row.get(2)? })).collect()
}

fn at(conn: &mut dyn Conn, path: &str) -> database::Result<i64> {
    Ok(conn.one("SELECT revision FROM content_edits WHERE path = ?1", args![path])?.unwrap_or(0))
}

fn put(conn: &mut dyn Conn, edit: &Edit, by: &str) -> database::Result<()> {
    conn.execute(
        "INSERT INTO content_head (id, revision) VALUES (1, 1)
         ON CONFLICT (id) DO UPDATE SET revision = content_head.revision + 1",
        &[],
    )?;
    let next: i64 = conn.one("SELECT revision FROM content_head WHERE id = 1", &[])?.unwrap_or(1);
    let now = database::now_ms(conn)?;
    conn.execute(
        "INSERT INTO content_edits (path, body, revision, author, changed_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (path) DO UPDATE SET body = excluded.body, revision = excluded.revision,
         author = excluded.author, changed_at = excluded.changed_at",
        args![edit.path, edit.text, next, by, now],
    )?;
    conn.execute(
        "INSERT INTO content_history (path, revision, body, author, changed_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        args![edit.path, next, edit.text, by, now],
    )?;
    let remembered = brand::content::EDITS_KEPT.number(1..=100_000, 20);
    conn.execute(
        "DELETE FROM content_history WHERE path = ?1 AND revision NOT IN
         (SELECT revision FROM content_history WHERE path = ?1 ORDER BY revision DESC LIMIT ?2)",
        args![edit.path, i64::try_from(remembered).unwrap_or(i64::MAX)],
    )?;
    Ok(())
}

impl Edits {
    pub fn open(reach: Arc<dyn Reach>, root: &Path, told: Box<dyn Fn() + Send + Sync>) -> Result<Edits, String> {
        prepared(reach.as_ref())?;
        Ok(Edits { reach, root: root.to_path_buf(), here: Mutex::default(), told })
    }

    fn held(&self) -> MutexGuard<'_, Here> {
        self.here.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn head(&self) -> i64 {
        self.held().head
    }

    pub fn sync(&self) -> Result<Vec<String>, String> {
        let mut here = self.held();
        let head = here.head;
        let rows = self.reach.database().read(|conn| since(conn, head)).map_err(|error| error.to_string())?;
        let mut changed = Vec::new();
        for row in rows {
            if let Err(error) = content::place_in(&self.root, &row.path, row.body.as_deref()) {
                return Err(format!("{}: {error}", row.path));
            }
            here.head = row.revision;
            here.paths.insert(row.path.clone(), row.revision);
            changed.push(row.path);
        }
        Ok(changed)
    }

    pub fn bring(&self, by: &str) -> Result<Vec<String>, String> {
        let found: Vec<Edit> = content::edited_in(&self.root)
            .into_iter()
            .filter_map(|path| {
                let text = std::fs::read_to_string(content::override_path(&self.root, &path)?).ok()?;
                Some(Edit { path, text: Some(text), seen: None })
            })
            .collect();
        let brought = self.reach.database().write(|conn| {
            let mut brought = Vec::new();
            for edit in &found {
                if at(conn, &edit.path)? == 0 {
                    put(conn, edit, by)?;
                    brought.push(edit.path.clone());
                }
            }
            if !brought.is_empty() {
                database::tell(conn, CHANNEL, "edits")?;
            }
            Ok(brought)
        });
        brought.map_err(|error| error.to_string())
    }

    pub fn set_aside(&self) -> Result<Vec<String>, String> {
        let known = {
            let rows = self.reach.database().read(|conn| since(conn, 0)).map_err(|error| error.to_string())?;
            rows.into_iter().map(|row| row.path).collect::<std::collections::HashSet<String>>()
        };
        let mut moved = Vec::new();
        for path in content::edited_in(&self.root).into_iter().filter(|path| !known.contains(path)) {
            let (Some(file), Some(aside)) = (
                content::override_path(&self.root, &path),
                content::override_path(&self.root.join(ASIDE), &path),
            ) else {
                continue;
            };
            let done = aside
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::rename(&file, &aside))
                .and_then(|()| content::place_in(&self.root, &path, None));
            done.map_err(|error| format!("{path}: {error}"))?;
            moved.push(path);
        }
        Ok(moved)
    }
}

impl Shelf for Edits {
    fn change(&self, edits: &[Edit], by: &str) -> Result<(), Refused> {
        let written = self.reach.database().write(|conn| {
            for edit in edits {
                let there = at(conn, &edit.path)?;
                if edit.seen.is_some_and(|seen| seen != there) {
                    return Ok(false);
                }
            }
            for edit in edits {
                put(conn, edit, by)?;
            }
            database::tell(conn, CHANNEL, "edits")?;
            Ok(true)
        });
        let written = written.map_err(|error| Refused::Failed(error.to_string()))?;
        let synced = self.sync().map_err(Refused::Failed);
        if !written {
            return Err(Refused::Overtaken);
        }
        (self.told)();
        synced.map(drop)
    }

    fn revision(&self, path: &str) -> i64 {
        self.held().paths.get(path).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod step_tests {
    #[test]
    fn a_step_that_does_more_than_add_is_declared_as_one_an_older_server_cannot_read() {
        assert!(super::STEPS.declared_right(), "set readable_from to the number of steps an instance must know");
    }
}
