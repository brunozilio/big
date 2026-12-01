use std::path::Path;

use database::args;
use domain::legacy::OWNER_DIR;
use domain::principal::LOCAL_USER;

use super::{BOARDS, Shared, document, done, once};
use crate::data_root::DataRoot;
use crate::providers::PROVIDERS;
use crate::settings::SETTINGS;
use crate::shared::revision;

pub(super) fn accounts_and_settings(root: &DataRoot, shared: &Shared) -> Result<(), String> {
    let accounts = root.providers().join(OWNER_DIR).join("providers.json");
    document(shared, "providers.json", PROVIDERS, OWNER_DIR, &accounts)?;
    let settings = root.users().join(OWNER_DIR).join("settings.json");
    document(shared, "settings.json", SETTINGS, OWNER_DIR, &settings)
}

fn folders(path: &Path) -> Vec<(String, std::path::PathBuf)> {
    let mut found: Vec<_> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()))
        .collect();
    found.sort();
    found
}

pub(super) fn task_boards(home: &Path, shared: &Shared) -> Result<(), String> {
    for (list, folder) in folders(&home.join(brand::DIR).join("tasks")) {
        document(shared, &format!("tasks/{list}"), BOARDS, &list, &folder.join("tasks.json"))?;
    }
    Ok(())
}

pub(super) fn agent_memories(home: &Path, shared: &Shared) -> Result<(), String> {
    for (_, owner) in folders(&home.join(brand::DIR).join("agent-memory")) {
        for (agent, folder) in folders(&owner) {
            agent_memory(shared, &agent, &folder)?;
        }
    }
    Ok(())
}

fn agent_memory(shared: &Shared, agent: &str, folder: &Path) -> Result<(), String> {
    let name = format!("agent-memory/{agent}");
    if done(&shared.db, &name)? {
        return Ok(());
    }
    let crate::shared::folders::Found { files, left } = crate::shared::folders::files_in(folder, crate::shared::big_files::Limits::INLINE, |_| false);
    for path in left {
        tracing::warn!(agent, path, "a file of an agent's memory was not brought: too big, too many or unreadable");
    }
    once(&shared.db, &name, |conn| {
        for (path, body) in &files {
            conn.execute(
                "INSERT INTO agent_files (owner, agent, path, body, revision) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (owner, agent, path) DO NOTHING",
                args![LOCAL_USER, agent, path, body, revision()],
            )?;
        }
        Ok(())
    })
}
