use std::path::{Path, PathBuf};

use objects::{ATTACHMENTS, Objects, Reference};

use crate::tools::Workspace;
use crate::tools::persisted;
use crate::transcript::{Block, Message};

const MOST_BROUGHT: usize = 64;

pub fn storage(workspace: &Workspace) -> Option<Objects> {
    workspace.services.objects.clone().or_else(objects::installed)
}

fn referred(objects: &Objects, reference: &Reference) -> Option<PathBuf> {
    if reference.0.space() != ATTACHMENTS {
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
        return referred(&storage(workspace)?, &reference);
    }
    let path = Path::new(text);
    if !path.is_absolute() || path.exists() {
        return None;
    }
    if persisted::is_saved(path) {
        return persisted::restored(&storage(workspace)?, path);
    }
    let attached = objects::Key::in_path(path, ATTACHMENTS)?;
    let id = attached.as_str().split('/').nth(1).unwrap_or_default();
    (id.len() >= 24 && objects::hexadecimal(id)).then(|| referred(&storage(workspace)?, &Reference(attached)))?
}

fn texts(message: &Message) -> impl Iterator<Item = &str> {
    message.blocks.iter().filter_map(|block| match block {
        Block::Text(text) => Some(text.as_str()),
        _ => None,
    })
}

pub fn brief(workspace: &mut Workspace, history: &[Message], asked: &Message) -> Option<String> {
    let objects = storage(workspace)?;
    let mut wanted: Vec<Reference> = Vec::new();
    for text in history.iter().chain(std::iter::once(asked)).flat_map(texts) {
        for reference in objects::find_all(text) {
            if !wanted.contains(&reference) {
                wanted.push(reference);
            }
        }
    }
    let here: Vec<(Reference, PathBuf)> = wanted
        .into_iter()
        .filter_map(|reference| referred(&objects, &reference).map(|path| (reference, path)))
        .collect();
    if here.is_empty() {
        return None;
    }
    workspace.read_dirs.extend(here.iter().filter_map(|(_, path)| path.parent().map(Path::to_path_buf)));
    let listed: Vec<String> =
        here.iter().map(|(reference, path)| format!("- {reference} is at {}", path.display())).collect();
    Some(format!(
        "# Attached files\n\nThe conversation names attached files by reference. File tools take the reference as a \
         path; on this machine the files are at:\n{}",
        listed.join("\n")
    ))
}

fn brought(objects: &Objects, text: &mut String, left: &mut usize) {
    for path in persisted::named_in(text) {
        if path.exists() || *left == 0 {
            continue;
        }
        *left -= 1;
        let Some(here) = persisted::restored(objects, &path) else { continue };
        if here != path {
            *text = text.replace(&path.display().to_string(), &here.display().to_string());
        }
    }
}

pub fn bring_back(workspace: Option<&Workspace>, history: &mut [Message]) {
    let Some(objects) = workspace.map_or_else(objects::installed, storage).filter(Objects::shared) else { return };
    let mut left = MOST_BROUGHT;
    for block in history.iter_mut().flat_map(|message| &mut message.blocks).rev() {
        match block {
            Block::Text(text) => brought(&objects, text, &mut left),
            Block::ToolResult { content, .. } | Block::ToolResultRich { content, .. } => {
                brought(&objects, content, &mut left);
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
        let (first, mut second) = (server(&one, &place), server(&two, &place));
        let key = Key::of(ATTACHMENTS, &["0123456789abcdef01234567", "meu anexo.txt"]).expect("key");
        let objects = storage(&first).expect("storage");
        objects.now().put(&key, b"oi".to_vec(), Put::of("text/plain")).expect("put");
        let reference = Reference(key.clone()).to_string();

        let prompt = Message::user(format!("leia\n\nAttachments:\n- {reference}"));
        let told = brief(&mut second, &[], &prompt).expect("told");
        let path = second.resolve(&reference);
        assert!(path.starts_with(two.path()) && told.contains(&format!("{reference} is at {}", path.display())), "{told}");
        assert_eq!(std::fs::read(&path).expect("file"), b"oi");
        assert!(second.may_read(&path), "the conversation carries it");
        assert!(!first.may_read(&second.resolve(&reference)));

        let old = format!("/gone/data/{}", key.as_str());
        assert_eq!(second.resolve(&old), path, "an absolute path written by another server");
        assert_eq!(second.resolve("/gone/data/attachments/ab/x.txt"), Path::new("/gone/data/attachments/ab/x.txt"));
        assert_eq!(brief(&mut second, &[], &Message::user("nothing attached")), None);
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
        let (first, second) = (server(&one, &place), server(&two, &place));
        let session = format!("s-{}", uuid::Uuid::new_v4());
        let dir = persisted::results_dir(&session);
        let path = dir.join("call_1.txt");
        let objects = storage(&first).expect("storage");
        persisted::write_kept(Some(&objects), &dir, &path, "whole output").expect("written");
        std::fs::remove_dir_all(&dir).expect("another server has no such folder");

        let elsewhere = path.display().to_string().replace(&std::env::temp_dir().display().to_string(), "/other/tmp/");
        let elsewhere = elsewhere.replace("//", "/");
        let mut history = vec![Message::user(format!("Full output saved to: {elsewhere}\nRead it."))];
        bring_back(Some(&second), &mut history);
        let told: Vec<&str> = texts(&history[0]).collect();
        assert!(told[0].contains(&path.display().to_string()), "{told:?}");
        assert_eq!(std::fs::read_to_string(&path).expect("restored"), "whole output");
        std::fs::remove_dir_all(&dir).expect("gone again");
        assert_eq!(second.resolve(&elsewhere), path);
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
