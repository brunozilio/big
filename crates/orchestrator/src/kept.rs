use std::path::{Path, PathBuf};

use base64::Engine as _;
use objects::{ATTACHMENTS, Key, Objects, Put};
use serde_json::{Value, json};

use crate::agent::Failure;
use domain::effect::ErrorClass;

const MOST_BYTES: u64 = 256 * 1024 * 1024;
const UNNAMED: &str = "evidencia";

fn inside(worktree: &Path, wanted: &str) -> Option<PathBuf> {
    let root = worktree.canonicalize().ok()?;
    let found = root.join(wanted).canonicalize().ok()?;
    let fits = std::fs::metadata(&found).is_ok_and(|meta| meta.is_file() && meta.len() <= MOST_BYTES);
    (found.starts_with(&root) && fits).then_some(found)
}

fn unkept(error: &objects::Failure) -> Failure {
    let class = match error {
        objects::Failure::Transient(_) | objects::Failure::Auth(_) => ErrorClass::Transient,
        _ => ErrorClass::Permanent,
    };
    Failure::Class(class, format!("the file could not be kept or read: {error}"))
}

fn copied(objects: &Objects, file: &Path, wanted: &str) -> objects::Result<Option<Value>> {
    let Ok(mut source) = std::fs::File::open(file) else { return Ok(None) };
    let mut spool = objects.spool()?;
    if !spool.copy(&mut source, MOST_BYTES)? {
        return Ok(None);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let name = objects::file_name(&name, UNNAMED);
    let key = Key::of(ATTACHMENTS, &[&id, &name])?;
    let kept = objects.now().put(&key, spool.finish()?, Put::of(media_type(&name)).if_absent())?;
    Ok(Some(json!({ "id": id, "name": name, "size": kept.size, "path": wanted })))
}

#[derive(Debug, Default)]
pub struct Keeping {
    pub kept: Vec<Value>,
    pub failed: Vec<Value>,
}

pub fn keep(objects: &Objects, worktree: &Path, wanted: &Value) -> Keeping {
    let listed = wanted.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut keeping = Keeping::default();
    for path in listed.iter().filter_map(Value::as_str) {
        let Some(file) = inside(worktree, path) else { continue };
        match copied(objects, &file, path) {
            Ok(kept) => keeping.kept.extend(kept),
            Err(error) => {
                tracing::warn!(%error, path, "a file could not be kept");
                keeping.failed.push(json!({ "path": path, "error": error.to_string() }));
            }
        }
    }
    keeping
}

pub fn owned(store: &store::Store, owner: &str, kept: &[Value]) {
    for id in kept.iter().filter_map(|file| file["id"].as_str()) {
        if let Err(error) = store.set_owner(store::ownership::ATTACHMENT, id, owner) {
            tracing::warn!(%error, "the owner of a kept file could not be recorded");
        }
    }
}

const MOST_SENT: u64 = 20 * 1024 * 1024;

pub const FILE: &str = "$file";

fn media_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "txt" | "log" => "text/plain",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

fn loaded(objects: &Objects, owner: &str, id: &str) -> objects::Result<Value> {
    let missing = || json!({ "id": id, "missing": true });
    if !objects::hexadecimal(id) {
        return Ok(missing());
    }
    let Some(key) = objects.now().first(&format!("{ATTACHMENTS}/{id}/"))? else { return Ok(missing()) };
    if !objects.allows(&key, Some(owner)) {
        return Ok(missing());
    }
    let Some(meta) = objects.now().head(&key)? else { return Ok(missing()) };
    let mut shown =
        json!({ "id": id, "name": key.name(), "size": meta.size, "contentType": media_type(key.name()) });
    if meta.size > MOST_SENT {
        shown["skipped"] = json!("too large");
        return Ok(shown);
    }
    match objects.now().read(&key, MOST_SENT)? {
        Some(bytes) => shown["base64"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes)),
        None => shown["missing"] = json!(true),
    }
    Ok(shown)
}

pub fn expand(objects: &Objects, owner: &str, value: &mut Value) -> Result<(), Failure> {
    match value {
        Value::Object(fields) => {
            if fields.len() == 1
                && let Some(id) = fields.get(FILE).and_then(Value::as_str).map(str::to_owned)
            {
                *value = loaded(objects, owner, &id).map_err(|error| unkept(&error))?;
                return Ok(());
            }
            fields.values_mut().try_for_each(|inner| expand(objects, owner, inner))
        }
        Value::Array(items) => items.iter_mut().try_for_each(|inner| expand(objects, owner, inner)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_reference_in_the_arguments_becomes_its_content_and_a_foreign_path_does_not() {
        let root = tempfile::tempdir().expect("root");
        let tree = root.path().join("tree");
        std::fs::create_dir_all(&tree).expect("tree");
        std::fs::write(tree.join("a.png"), "png").expect("shot");
        let objects = Objects::folder(root.path().join("data"));
        let kept = keep(&objects, &tree, &json!(["a.png"])).kept;
        let id = kept[0]["id"].as_str().expect("id").to_owned();
        let mut args =
            json!({ "issue": "T-1", "files": [{ "$file": id }, { "$file": "../tree" }, { "$file": "x", "more": 1 }] });
        expand(&objects, "ana", &mut args).expect("read");
        assert_eq!(
            args["files"][0],
            json!({ "id": id, "name": "a.png", "size": 3, "contentType": "image/png", "base64": "cG5n" })
        );
        assert_eq!(args["files"][1]["missing"], true);
        assert_eq!(args["files"][2], json!({ "$file": "x", "more": 1 }));
        assert_eq!(args["issue"], "T-1");
    }

    #[test]
    fn files_inside_the_worktree_are_copied_and_the_rest_is_skipped() {
        let root = tempfile::tempdir().expect("root");
        let tree = root.path().join("tree");
        std::fs::create_dir_all(tree.join("shots")).expect("tree");
        std::fs::write(tree.join("shots/a.png"), "png").expect("shot");
        std::fs::write(root.path().join("secret.txt"), "x").expect("outside");
        let objects = Objects::folder(root.path().join("data"));
        let wanted = json!(["shots/a.png", "../secret.txt", "missing.webm", "shots"]);
        let kept = keep(&objects, &tree, &wanted).kept;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0]["name"], "a.png");
        assert_eq!(kept[0]["path"], "shots/a.png");
        let key = Key::of(ATTACHMENTS, &[kept[0]["id"].as_str().expect("id"), "a.png"]).expect("key");
        assert_eq!(objects.now().read(&key, 10).expect("read").as_deref(), Some(b"png".as_slice()));
    }

    #[test]
    fn evidence_kept_by_one_server_is_sent_by_another_and_a_storage_that_fails_is_said() {
        let root = tempfile::tempdir().expect("root");
        let tree = root.path().join("tree");
        std::fs::create_dir_all(&tree).expect("tree");
        std::fs::write(tree.join("a.png"), "png").expect("shot");
        let place = objects::testing::Place::start();
        let server = |name: &str| Objects::remote(root.path().join(name), place.remote(""));
        let kept = keep(&server("one"), &tree, &json!(["a.png"])).kept;
        let mut args = json!([{ "$file": kept[0]["id"] }]);
        expand(&server("two"), "ana", &mut args).expect("read");
        assert_eq!(args[0]["base64"], "cG5n");
        place.refuse(&[500; 8]);
        let failed = keep(&server("one"), &tree, &json!(["a.png"]));
        assert_eq!((failed.kept.len(), &failed.failed[0]["path"]), (0, &json!("a.png")));
        place.refuse(&[500; 8]);
        let sent = expand(&server("two"), "ana", &mut json!([{ "$file": kept[0]["id"] }]));
        assert!(matches!(sent, Err(Failure::Class(ErrorClass::Transient, _))), "not sent as missing: {sent:?}");
    }

    #[derive(Debug)]
    struct Hers;

    impl objects::Access for Hers {
        fn may_read(&self, _: &Key, owner: Option<&str>) -> Result<bool, String> {
            Ok(owner == Some("ana"))
        }
    }

    #[test]
    fn a_file_of_someone_else_is_never_sent() {
        let root = tempfile::tempdir().expect("root");
        let objects = Objects::folder(root.path()).guarded(std::sync::Arc::new(Hers));
        let key = Key::of(ATTACHMENTS, &["ab12", "a.txt"]).expect("key");
        objects.now().put(&key, b"x".to_vec(), Put::of("text/plain")).expect("put");
        for (owner, missing) in [("ana", false), ("bia", true)] {
            let mut args = json!({ "$file": "ab12" });
            expand(&objects, owner, &mut args).expect("read");
            assert_eq!(args["missing"] == true, missing, "{owner}: {args}");
        }
    }
}
