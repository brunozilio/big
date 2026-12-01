use std::path::{Path, PathBuf};

use agent_engine::scope::Scope;
use brand::features as flags;
use domain::features::on;
use domain::memory::{Memory, team};
use domain::redact::Redactor;

pub fn folder(project: &Path) -> PathBuf {
    project.join(brand::DIR).join("memory")
}

pub fn load(gate: &Scope, redactor: &Redactor) -> Vec<Memory> {
    load_in(gate.cwd(), redactor)
}

fn own(project: &Path, file: &Path) -> bool {
    if !brand::tenants::several() {
        return true;
    }
    let real = |path: &Path| path.canonicalize().ok();
    real(project).zip(real(file)).is_some_and(|(project, file)| file.starts_with(project) && file.is_file())
}

pub fn load_in(project: &Path, redactor: &Redactor) -> Vec<Memory> {
    if !on(flags::TEAM_MEMORY.get()) {
        return Vec::new();
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder(project))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md") && own(project, path))
        .collect();
    files.sort();
    files
        .iter()
        .enumerate()
        .filter_map(|(at, path)| {
            let text = std::fs::read_to_string(path).ok()?;
            let name = path.file_name()?.to_string_lossy().into_owned();
            team::parse(at, &name, &text, redactor)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use domain::memory::{Author, MemoryId, MemoryKind};

    use super::*;

    #[test]
    fn a_shared_memory_is_read_back_by_everyone_in_the_project() {
        let project = tempfile::tempdir().expect("project");
        let mine = Memory {
            owner: None,
            id: MemoryId(4),
            kind: MemoryKind::Procedural,
            text: "Run make check before pushing.".into(),
            tags: vec!["ci".into()],
            created: 0,
            origin: None,
            author: Author::Agent,
            history: Vec::new(),
            uses: 0,
            last_used: 0,
            touches: vec!["ci".into()],
            credit: None,
            lineage: None,
        };

        let gate = Scope::at(project.path(), None);
        let (name, text) = team::file(&mine, &team::Sharer::default());
        std::fs::create_dir_all(folder(project.path())).expect("folder");
        std::fs::write(folder(project.path()).join(name), text).expect("shared");
        let loaded = load(&gate, &Redactor::default());

        assert_eq!(loaded.len(), 1);
        assert!(team::is_team(loaded[0].id));
        assert_eq!(
            (loaded[0].kind, loaded[0].text.as_str()),
            (MemoryKind::Procedural, "Run make check before pushing.")
        );
        assert_eq!(loaded[0].touches, ["ci"]);
    }

    #[cfg(unix)]
    #[test]
    fn with_several_people_a_shared_memory_is_read_only_inside_the_project() {
        brand::tenants::force(true);
        let (project, other) = (tempfile::tempdir().expect("project"), tempfile::tempdir().expect("other"));
        std::fs::create_dir_all(folder(project.path())).expect("folder");
        std::fs::write(other.path().join("secret.md"), "what another person keeps").expect("secret");
        std::fs::write(folder(project.path()).join("own.md"), "ours").expect("own");
        std::os::unix::fs::symlink(other.path().join("secret.md"), folder(project.path()).join("x.md")).expect("link");
        let texts = |project: &Path| -> Vec<String> {
            load_in(project, &Redactor::default()).into_iter().map(|memory| memory.text).collect()
        };
        assert_eq!(texts(project.path()), ["ours"]);
        std::fs::remove_dir_all(folder(project.path())).expect("removed");
        std::os::unix::fs::symlink(other.path(), folder(project.path())).expect("linked folder");
        assert!(texts(project.path()).is_empty());
    }
}
