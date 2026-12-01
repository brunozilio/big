mod files;
mod rows;
mod sessions;

#[cfg(test)]
mod tests;

use std::path::Path;
use std::time::Duration;

use database::{Conn, args};

use super::Shared;
use super::boards::BOARDS;
use super::documents;
use crate::data_root::DataRoot;
use crate::db::Db;
use crate::services::LocalServices;

const CLAIM: &str = "import-local";
const WAIT: Duration = Duration::from_secs(600);

pub type OwnerOf<'a> = dyn Fn(&str) -> Option<String> + Sync + 'a;

pub const TABLES: [&str; 18] = [
    "agent_files",
    "claims",
    "imported_files",
    "kept_documents",
    "learned_edits",
    "memories",
    "memory_books",
    "memory_undo_points",
    "schema_version",
    "sealed_secrets",
    "session_answers",
    "session_checkpoints",
    "session_contents",
    "session_entries",
    "session_logs",
    "session_said",
    "sessions",
    "tallies",
];

fn done(db: &Db, name: &str) -> Result<bool, String> {
    let found =
        db.read(|conn| conn.one::<i64>("SELECT COUNT(*) FROM imported_files WHERE name = ?1", args![name]));
    Ok(found.map_err(|error| error.to_string())?.unwrap_or(0) > 0)
}

fn mark(conn: &mut dyn Conn, name: &str) -> database::Result<()> {
    let now = database::now_ms(conn)?;
    conn.execute("INSERT INTO imported_files (name, at) VALUES (?1, ?2) ON CONFLICT DO NOTHING", args![name, now])?;
    Ok(())
}

fn once(db: &Db, name: &str, import: impl FnOnce(&mut dyn Conn) -> database::Result<()> + Send) -> Result<(), String> {
    if done(db, name)? {
        return Ok(());
    }
    let imported = db.write(|conn| {
        import(conn)?;
        mark(conn, name)
    });
    imported.map_err(|error| format!("{name} could not be imported: {error}"))
}

pub(crate) fn anything_kept(root: &DataRoot, home: Option<&Path>) -> bool {
    let kept = root.database().is_some_and(|file| file.is_file())
        || root.secrets().is_some_and(|dir| dir.join("secrets.json").is_file())
        || [root.providers(), root.users(), root.sessions()].iter().any(|dir| dir.is_dir());
    kept || home.is_some_and(|home| {
        let own = home.join(brand::DIR);
        own.join("tasks").is_dir() || own.join("agent-memory").is_dir()
    })
}

pub(crate) fn local(services: &LocalServices, shared: &Shared, owner_of: &OwnerOf<'_>) -> Result<(), String> {
    let home = services.home();
    if !anything_kept(&services.root, home.as_deref()) {
        return Ok(());
    }
    let held = shared.claims.within(CLAIM, WAIT)?;
    let _held = held.ok_or("another server is still importing what was kept on this machine")?;
    rows::catalog_and_memories(&services.root, shared)?;
    files::accounts_and_settings(&services.root, shared)?;
    secrets(services, shared)?;
    sessions::conversations(&services.root, shared, owner_of)?;
    if let Some(home) = home {
        files::task_boards(&home, shared)?;
        files::agent_memories(&home, shared)?;
    }
    Ok(())
}

fn secrets(services: &LocalServices, shared: &Shared) -> Result<(), String> {
    const NAME: &str = "secrets.json";
    if done(&shared.db, NAME)? {
        return Ok(());
    }
    for (name, secrets) in crate::secrets::kept_on_this_machine(&services.root)? {
        services.secrets.add(&name, &secrets)?;
    }
    once(&shared.db, NAME, |_| Ok(()))
}

fn document(shared: &Shared, name: &str, kind: &str, id: &str, file: &Path) -> Result<(), String> {
    if done(&shared.db, name)? || !file.is_file() {
        return Ok(());
    }
    let text = std::fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    if let Err(error) = serde_json::from_str::<serde_json::Value>(&text) {
        tracing::warn!(%error, file = %file.display(), "a file that does not parse was not imported");
        return Ok(());
    }
    once(&shared.db, name, |conn| {
        if !documents::put_first(conn, kind, id, &text)? {
            tracing::warn!(kind, id, "the shared database already has these; the ones of this machine were left out");
        }
        Ok(())
    })
}
