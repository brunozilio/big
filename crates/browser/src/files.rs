use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use objects::{ATTACHMENTS, Failure, Key, Objects, Put, Reference};
use serde_json::{Value, json};

pub const CONVERSATION: &str = "conversation";
pub const LOOSE: &str = "loose";

#[derive(Debug, Clone)]
pub struct Kept<'a> {
    pub objects: &'a Objects,
    pub session: &'a str,
    pub owner: Option<String>,
}

fn spaces() -> [&'static str; 2] {
    [ATTACHMENTS, brand::browser::FILES_FOLDER.get()]
}

impl Kept<'_> {
    fn key_of(&self, asked: &Path) -> Option<Key> {
        if !asked.is_absolute() {
            return None;
        }
        if asked.exists() {
            return self.objects.key_here(asked, &spaces());
        }
        spaces().iter().find_map(|space| Key::in_path(asked, space))
    }

    fn found(&self, path: &str) -> Result<PathBuf, String> {
        let asked = Path::new(path);
        let key = match Reference::parse(path) {
            Some(reference) if reference.0.space() == ATTACHMENTS => Some(reference.0),
            Some(_) => return Err(not_shared(path)),
            None => self.key_of(asked),
        };
        let Some(key) = key else { return Ok(asked.to_path_buf()) };
        if !self.objects.allows(&key, self.owner.as_deref()) {
            return Err(not_shared(path));
        }
        Ok(self.objects.now().local(&key).ok().flatten().unwrap_or_else(|| asked.to_path_buf()))
    }
}

fn not_shared(path: &str) -> String {
    format!("{path} is not a file shared with this session.")
}

pub fn attach(input: &Value, roots: &[PathBuf], limit: u64, kept: &Kept<'_>) -> Result<Value, String> {
    let paths: Vec<&str> =
        input["paths"].as_array().map(|paths| paths.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if paths.is_empty() {
        return Err("Give `paths`: one or more absolute paths of files to upload.".to_owned());
    }
    let local: Vec<PathBuf> = paths.iter().map(|path| kept.found(path)).collect::<Result<_, String>>()?;
    let allowed: Vec<PathBuf> = roots.iter().filter_map(|root| root.canonicalize().ok()).collect();
    let mut total = 0;
    let mut files = Vec::new();
    for (path, local) in paths.iter().zip(local) {
        let file = shared(&local, &allowed)?;
        let bytes = std::fs::read(&file).map_err(|error| format!("Could not read {path}: {error}"))?;
        total += bytes.len() as u64;
        if total > limit {
            return Err(format!(
                "The files add up to more than {} MB; upload fewer or smaller files per call.",
                limit / (1024 * 1024)
            ));
        }
        let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        files.push(json!({ "name": name, "mimeType": mime(&name), "data": STANDARD.encode(bytes) }));
    }
    let mut prepared = input.clone();
    prepared["files"] = json!(files);
    Ok(prepared)
}

fn shared(path: &Path, allowed: &[PathBuf]) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!("{} is not an absolute path.", path.display()));
    }
    let real = path.canonicalize().map_err(|_| format!("{} does not exist.", path.display()))?;
    if !real.is_file() {
        return Err(format!("{} is not a file.", path.display()));
    }
    if !allowed.iter().any(|root| real.starts_with(root)) {
        return Err(format!(
            "{} is not in a folder shared with this session; only files under the session's folders can be uploaded.",
            path.display()
        ));
    }
    Ok(real)
}

pub fn mime(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

pub fn stamp() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis()).unwrap_or_default()
}

fn unique() -> String {
    let mut bytes = [0_u8; 12];
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn folder_of(session: &str) -> (&'static str, String) {
    let plain = |letter: char| letter.is_ascii_alphanumeric() || letter == '-' || letter == '_';
    if !session.is_empty() && session.len() <= 64 && session.chars().all(plain) {
        return (CONVERSATION, session.to_owned());
    }
    (LOOSE, objects::file_name(&session.replace([':', '/'], "-"), LOOSE))
}

pub fn keep(kept: &Kept<'_>, name: &str, bytes: Vec<u8>) -> Result<PathBuf, String> {
    let failed = |error: Failure| format!("Could not keep {name}: {error}");
    let (group, session) = folder_of(kept.session);
    let mark = objects::marked(kept.owner.as_deref());
    let key = Key::of(brand::browser::FILES_FOLDER.get(), &[group, &session, &mark, &unique(), name]).map_err(failed)?;
    kept.objects.now().put(&key, bytes, Put::of(mime(name)).if_absent()).map_err(failed)?;
    let local = kept.objects.now().local(&key).map_err(failed)?;
    local.ok_or_else(|| format!("Could not keep {name}: it is gone"))
}

pub fn save_images(mut answer: Value, kept: &Kept<'_>) -> Value {
    let Some(parts) = answer["content"].as_array_mut() else { return answer };
    let mut saved = Vec::new();
    for part in parts.iter().filter(|part| part["type"] == "image") {
        let data = part["data"].as_str().unwrap_or_default();
        let extension = if part["mimeType"] == "image/png" { "png" } else { "jpg" };
        let kept = STANDARD
            .decode(data)
            .map_err(|error| error.to_string())
            .and_then(|bytes| keep(kept, &format!("screenshot-{}.{extension}", stamp()), bytes));
        saved.push(match kept {
            Ok(path) => format!("Saved to: {}", path.display()),
            Err(error) => format!("Could not save the image: {error}"),
        });
    }
    if !saved.is_empty() {
        parts.push(json!({ "type": "text", "text": saved.join("\n") }));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_under_a_shared_folder_are_read() {
        let shared_dir = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let other = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let inside = shared_dir.path().join("a.png");
        let outside = other.path().join("b.txt");
        std::fs::write(&inside, b"png").unwrap_or_default();
        std::fs::write(&outside, b"txt").unwrap_or_default();
        let roots = vec![shared_dir.path().to_path_buf()];
        let input = json!({ "paths": [inside.display().to_string()], "ref": "ref_1", "tabId": 1 });
        let objects = Objects::folder(other.path().join("data"));
        let kept = Kept { objects: &objects, session: "s-1", owner: None };
        let prepared = attach(&input, &roots, 1024, &kept).unwrap_or_default();
        assert_eq!(prepared["files"][0]["name"], "a.png");
        assert_eq!(prepared["files"][0]["mimeType"], "image/png");
        assert_eq!(prepared["files"][0]["data"], STANDARD.encode(b"png"));
        let refused = attach(&json!({ "paths": [outside.display().to_string()] }), &roots, 1024, &kept);
        assert!(refused.is_err_and(|error| error.contains("not in a folder shared")));
        assert!(attach(&json!({ "paths": ["relative.txt"] }), &roots, 1024, &kept).is_err());
        assert!(attach(&input, &roots, 2, &kept).is_err_and(|error| error.contains("MB")));
        assert!(attach(&json!({ "paths": [] }), &roots, 1024, &kept).is_err());
    }

    #[test]
    fn images_asked_to_be_saved_land_in_the_folder_and_are_named_in_the_answer() {
        let folder = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let answer = json!({ "content": [
            { "type": "text", "text": "Successfully captured screenshot" },
            { "type": "image", "data": STANDARD.encode(b"jpeg"), "mimeType": "image/jpeg" }
        ]});
        let saved = save_images(answer, &Kept { objects: &Objects::folder(folder.path()), session: "external:1", owner: None });
        let note = saved["content"][2]["text"].as_str().unwrap_or_default().to_owned();
        let path = note.trim_start_matches("Saved to: ");
        assert_eq!(std::fs::read(path).unwrap_or_default(), b"jpeg");
    }

    #[derive(Debug)]
    struct Marked;

    impl objects::Access for Marked {
        fn may_read(&self, key: &Key, owner: Option<&str>) -> Result<bool, String> {
            let mark = objects::marked(owner);
            let theirs = key.space() == ATTACHMENTS && owner == Some("ana");
            Ok(owner.is_some() && (theirs || key.as_str().contains(&format!("/{mark}/"))))
        }
    }

    fn settings(dir: &std::io::Result<tempfile::TempDir>, place: &objects::testing::Place) -> crate::Settings {
        let data = dir.as_ref().map(|dir| dir.path().to_path_buf()).unwrap_or_else(|_| unreachable!());
        let objects = Objects::remote(&data, place.remote("")).guarded(std::sync::Arc::new(Marked));
        crate::Settings::configured(&data, objects)
    }

    fn of<'a>(settings: &'a crate::Settings, owner: &str) -> Kept<'a> {
        let owner = Some(owner.to_owned());
        Kept { objects: &settings.objects, session: "s-1", owner }
    }

    #[test]
    fn a_screenshot_kept_by_one_server_is_uploaded_by_another_and_never_by_someone_else() {
        let place = objects::testing::Place::start();
        let (one, two) = (tempfile::tempdir(), tempfile::tempdir());
        let (first, second) = (settings(&one, &place), settings(&two, &place));
        let kept = keep(&of(&first, "ana"), "shot.png", b"png".to_vec()).unwrap_or_else(|error| panic!("{error}"));
        let again = keep(&of(&first, "ana"), "shot.png", b"gif".to_vec()).unwrap_or_else(|error| panic!("{error}"));
        assert_ne!(kept, again, "two files of the same name do not replace each other");
        assert!(one.is_ok_and(|dir| dir.close().is_ok()), "the first server is gone with its disk");
        let asked = |owner: &str, path: String| {
            attach(&json!({ "paths": [path] }), &second.shared(), 1024, &of(&second, owner))
        };
        let path = kept.display().to_string();
        assert!(asked("bia", path.clone()).is_err(), "before it is here");
        let sent = asked("ana", path.clone()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(sent["files"][0]["data"], json!(STANDARD.encode(b"png")));
        let key = second.objects.local_root(brand::browser::FILES_FOLDER.get()).join("conversation/s-1");
        assert!(key.exists() && asked("bia", path).is_err(), "and after");
        let key = Key::of(ATTACHMENTS, &["ab", "a.txt"]).unwrap_or_else(|error| panic!("{error}"));
        let put = second.objects.now().put(&key, b"txt".to_vec(), Put::of("text/plain"));
        assert!(put.is_ok(), "{put:?}");
        let reference = Reference(key.clone()).to_string();
        assert!(asked("bia", reference.clone()).is_err() && asked("ana", reference).is_ok());
        let local = second.objects.local_root(ATTACHMENTS).join("ab/a.txt").display().to_string();
        assert!(asked("bia", local.clone()).is_err() && asked("ana", local).is_ok(), "the copy on this server");
        let private = Key::of("artifacts", &["ab", "a.txt"]).unwrap_or_else(|error| panic!("{error}"));
        let put = second.objects.now().put(&private, b"txt".to_vec(), Put::of("text/plain"));
        assert!(put.is_ok() && asked("ana", Reference(private).to_string()).is_err());
    }

    #[test]
    fn a_file_is_kept_under_its_conversation_and_apart_when_there_is_none() {
        assert_eq!(folder_of("5f0c-a_1"), (CONVERSATION, "5f0c-a_1".to_owned()));
        assert_eq!(folder_of("external:ab"), (LOOSE, "external-ab".to_owned()));
        assert_eq!(folder_of("../x"), (LOOSE, "..-x".to_owned()));
    }
}
