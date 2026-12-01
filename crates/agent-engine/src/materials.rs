use std::path::{Path, PathBuf};

use objects::{ATTACHMENTS, Objects, Reference};

use crate::tools::Workspace;
use crate::tools::persisted;
use crate::transcript::{Block, Message};

const MOST_BROUGHT: usize = 64;

pub fn storage(workspace: &Workspace) -> Option<Objects> {
    workspace.services.objects.clone().or_else(objects::installed)
}

const REFUSED: &str = "/file-not-shared-with-this-run";

fn spaces() -> [&'static str; 3] {
    [ATTACHMENTS, brand::browser::FILES_FOLDER.get(), domain::tools::artifact::FOLDER]
}

fn referred(workspace: &Workspace, objects: &Objects, reference: &Reference) -> Option<PathBuf> {
    if reference.0.space() != ATTACHMENTS || !objects.allows(&reference.0, workspace.owner.as_deref()) {
        return None;
    }
    match objects.now().local(&reference.0) {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%error, "an attachment could not be brought to this server");
            None
        }
    }
}

pub fn local(workspace: &Workspace, text: &str) -> Option<PathBuf> {
    if let Some(reference) = Reference::parse(text) {
        return referred(workspace, &storage(workspace)?, &reference);
    }
    let path = if Path::new(text).is_absolute() { PathBuf::from(text) } else { workspace.cwd.join(text) };
    if path.exists() {
        let refused = storage(workspace)?.refuses(&path, &spaces(), workspace.owner.as_deref());
        return refused.then(|| PathBuf::from(REFUSED));
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return None;
    }
    if persisted::is_saved(path) {
        let own = persisted::session_of(path).as_deref() == Some(workspace.session_id.as_str());
        return own.then(|| persisted::restored(&storage(workspace)?, path))?;
    }
    let attached = objects::Key::in_path(path, ATTACHMENTS)?;
    let id = attached.as_str().split('/').nth(1).unwrap_or_default();
    (id.len() >= 24 && objects::hexadecimal(id)).then(|| referred(workspace, &storage(workspace)?, &Reference(attached)))?
}

fn texts(message: &Message) -> impl Iterator<Item = &str> {
    message.blocks.iter().filter_map(|block| match block {
        Block::Text(text) => Some(text.as_str()),
        _ => None,
    })
}

fn located<'a>(workspace: &Workspace, texts: impl Iterator<Item = &'a str>) -> Option<String> {
    let objects = storage(workspace)?;
    let mut wanted: Vec<Reference> = Vec::new();
    for reference in texts.flat_map(objects::find_all) {
        if !wanted.contains(&reference) {
            wanted.push(reference);
        }
    }
    let here: Vec<(Reference, PathBuf)> = wanted
        .into_iter()
        .filter_map(|reference| referred(workspace, &objects, &reference).map(|path| (reference, path)))
        .collect();
    if here.is_empty() {
        return None;
    }
    workspace.services.attached.add(here.iter().filter_map(|(_, path)| path.parent()));
    let listed: Vec<String> =
        here.iter().map(|(reference, path)| format!("- {reference} is at {}", path.display())).collect();
    Some(format!(
        "# Attached files\n\nThe conversation names attached files by reference. File tools take the reference as a \
         path; on this machine the files are at:\n{}",
        listed.join("\n")
    ))
}

pub fn brief(workspace: &Workspace, history: &[Message], asked: &Message) -> Option<String> {
    located(workspace, history.iter().chain(std::iter::once(asked)).flat_map(texts))
}

pub fn arrived(workspace: &Workspace, text: &str) -> Option<String> {
    located(workspace, std::iter::once(text))
}

fn brought(objects: &Objects, session: &str, text: &mut String, left: &mut usize) {
    for path in persisted::named_in(text) {
        if path.exists() || *left == 0 || persisted::session_of(&path).as_deref() != Some(session) {
            continue;
        }
        *left -= 1;
        let Some(here) = persisted::restored(objects, &path) else { continue };
        if here != path {
            *text = text.replace(&path.display().to_string(), &here.display().to_string());
        }
    }
}

pub fn bring_back(objects: Option<&Objects>, session: &str, history: &mut [Message]) {
    let Some(objects) = objects.filter(|objects| objects.shared()) else { return };
    let mut left = MOST_BROUGHT;
    for block in history.iter_mut().flat_map(|message| &mut message.blocks).rev() {
        match block {
            Block::Text(text) => brought(objects, session, text, &mut left),
            Block::ToolResult { content, .. } | Block::ToolResultRich { content, .. } => {
                brought(objects, session, content, &mut left);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use objects::testing::Place;
    use objects::{Key, Put};

    use super::*;

    fn server(dir: &tempfile::TempDir, place: &Place) -> Workspace {
        let mut workspace = Workspace::new(dir.path());
        workspace.services.objects = Some(Objects::remote(dir.path().join("data"), place.remote("")));
        workspace
    }

    #[test]
    fn a_reference_made_on_one_server_is_a_readable_file_on_the_server_that_runs_the_agent() {
        let place = Place::start();
        let (one, two) = (tempfile::tempdir().expect("one"), tempfile::tempdir().expect("two"));
        let (first, second) = (server(&one, &place), server(&two, &place));
        let key = Key::of(ATTACHMENTS, &["0123456789abcdef01234567", "meu anexo.txt"]).expect("key");
        let objects = storage(&first).expect("storage");
        objects.now().put(&key, b"oi".to_vec(), Put::of("text/plain")).expect("put");
        let reference = Reference(key.clone()).to_string();

        let prompt = Message::user(format!("leia\n\nAttachments:\n- {reference}"));
        let told = brief(&second, &[], &prompt).expect("told");
        let path = second.resolve(&reference);
        assert!(path.starts_with(two.path()) && told.contains(&format!("{reference} is at {}", path.display())), "{told}");
        assert_eq!(std::fs::read(&path).expect("file"), b"oi");
        assert!(second.may_read(&path), "the conversation carries it");
        assert!(!first.may_read(&second.resolve(&reference)));

        let old = format!("/gone/data/{}", key.as_str());
        assert_eq!(second.resolve(&old), path, "an absolute path written by another server");
        assert_eq!(second.resolve("/gone/data/attachments/ab/x.txt"), Path::new("/gone/data/attachments/ab/x.txt"));
        assert_eq!(brief(&second, &[], &Message::user("nothing attached")), None);
    }

    #[test]
    fn a_reference_to_anything_but_an_attachment_gives_no_file() {
        let place = Place::start();
        let dir = tempfile::tempdir().expect("dir");
        let workspace = server(&dir, &place);
        let key = Key::of("artifacts", &["ab", "meta.json"]).expect("key");
        let objects = storage(&workspace).expect("storage");
        objects.now().put(&key, b"{}".to_vec(), Put::of("application/json")).expect("put");
        assert_eq!(local(&workspace, &Reference(key).to_string()), None);
    }

    #[test]
    fn what_a_conversation_saved_on_one_server_is_there_when_it_goes_on_in_another() {
        let place = Place::start();
        let (one, two) = (tempfile::tempdir().expect("one"), tempfile::tempdir().expect("two"));
        let (first, mut second) = (server(&one, &place), server(&two, &place));
        let session = format!("s-{}", uuid::Uuid::new_v4());
        let dir = persisted::results_dir(&session);
        let path = dir.join("call_1.txt");
        let objects = storage(&first).expect("storage");
        persisted::write_kept(Some(&objects), &dir, &path, "whole output").expect("written");
        std::fs::remove_dir_all(&dir).expect("another server has no such folder");

        let elsewhere = path.display().to_string().replace(&std::env::temp_dir().display().to_string(), "/other/tmp/");
        let elsewhere = elsewhere.replace("//", "/");
        let mut history = vec![Message::user(format!("Full output saved to: {elsewhere}\nRead it."))];
        bring_back(storage(&second).as_ref(), "another", &mut history);
        assert!(!path.exists(), "only for the conversation that saved it");
        bring_back(storage(&second).as_ref(), &session, &mut history);
        let told: Vec<&str> = texts(&history[0]).collect();
        assert!(told[0].contains(&path.display().to_string()), "{told:?}");
        assert_eq!(std::fs::read_to_string(&path).expect("restored"), "whole output");
        std::fs::remove_dir_all(&dir).expect("gone again");
        assert_eq!(second.resolve(&elsewhere), Path::new(&elsewhere), "another conversation's");
        assert!(!path.exists());
        second.session_id = session;
        assert_eq!(second.resolve(&elsewhere), path);
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[derive(Debug)]
    struct Anas;

    impl objects::Access for Anas {
        fn may_read(&self, _: &Key, owner: Option<&str>) -> Result<bool, String> {
            if owner == Some("broken") { Err("no database".into()) } else { Ok(owner == Some("ana")) }
        }
    }

    #[test]
    fn a_file_of_someone_else_is_never_resolved_however_it_is_named() {
        let place = Place::start();
        let dir = tempfile::tempdir().expect("dir");
        let key = Key::of(ATTACHMENTS, &["0123456789abcdef01234567", "segredo.txt"]).expect("key");
        let remote = Objects::remote(dir.path().join("data"), place.remote(""));
        remote.now().put(&key, b"dela".to_vec(), Put::of("text/plain")).expect("put");
        let folder = Objects::folder(dir.path().join("folder"));
        folder.now().put(&key, b"dela".to_vec(), Put::of("text/plain")).expect("put");
        for objects in [remote, folder] {
            let objects = objects.guarded(std::sync::Arc::new(Anas));
            let run = |owner: Option<&str>| {
                let mut workspace = Workspace::new(dir.path());
                workspace.services.objects = Some(objects.clone());
                workspace.owner = owner.map(str::to_owned);
                workspace
            };
            let reference = Reference(key.clone()).to_string();
            let prompt = Message::user(format!("leia {reference}"));
            let gone = format!("/gone/data/{key}");
            for other in [None, Some("bia"), Some("broken")] {
                let theirs = run(other);
                assert_eq!(brief(&theirs, &[], &prompt), None, "{other:?}");
                assert_eq!(arrived(&theirs, &reference), None);
                assert!(!theirs.resolve(&reference).exists() && !theirs.resolve(&gone).exists());
            }
            let hers = run(Some("ana"));
            assert!(brief(&hers, &[], &prompt).is_some());
            let path = hers.resolve(&reference);
            assert_eq!(std::fs::read(&path).expect("file"), b"dela");
            let theirs = run(Some("bia"));
            let around = path.parent().expect("parent").join("../0123456789abcdef01234567/segredo.txt");
            for named in [path.clone(), around] {
                assert!(!theirs.resolve(&named.display().to_string()).exists(), "{}", named.display());
            }
            let relative = path.strip_prefix(dir.path()).expect("inside").display().to_string();
            assert!(!theirs.resolve(&relative).exists() && hers.resolve(&relative).exists());
            std::fs::write(dir.path().join("own.txt"), "x").expect("own");
            assert!(theirs.resolve("own.txt").exists());
        }
    }

    #[test]
    fn a_reference_in_a_message_sent_mid_run_is_told_and_becomes_readable() {
        let place = Place::start();
        let dir = tempfile::tempdir().expect("dir");
        let mut workspace = server(&dir, &place);
        workspace.cwd = dir.path().join("project");
        let key = Key::of(ATTACHMENTS, &["0123456789abcdef01234567", "a.txt"]).expect("key");
        storage(&workspace).expect("storage").now().put(&key, b"x".to_vec(), Put::of("text/plain")).expect("put");
        let path = objects_path(&workspace, &key);
        assert!(!workspace.may_read(&path));
        let told = arrived(&workspace, &format!("e este: {}", Reference(key))).expect("told");
        assert!(told.contains(&path.display().to_string()), "{told}");
        assert!(workspace.may_read(&path) && workspace.fork(Default::default()).may_read(&path));
    }

    fn objects_path(workspace: &Workspace, key: &Key) -> PathBuf {
        let objects = storage(workspace).expect("storage");
        objects.local_root(ATTACHMENTS).join(key.as_str().split_once('/').expect("key").1)
    }
}
