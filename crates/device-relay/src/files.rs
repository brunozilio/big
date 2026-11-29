use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

pub fn upload(paths: &[String], roots: &[PathBuf], limit: u64) -> Result<Value, String> {
    if paths.is_empty() {
        return Err("Give one or more absolute paths of files to upload.".to_owned());
    }
    let allowed: Vec<PathBuf> = roots.iter().filter_map(|root| root.canonicalize().ok()).collect();
    let mut total = 0;
    let mut files = Vec::new();
    for path in paths {
        let file = shared(Path::new(path), &allowed)?;
        let bytes = std::fs::read(&file).map_err(|error| format!("Could not read {path}: {error}"))?;
        total += bytes.len() as u64;
        if total > limit {
            return Err(format!(
                "The files add up to more than {} MB; upload fewer or smaller files per call.",
                limit / (1024 * 1024)
            ));
        }
        let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        files.push(json!({
            "name": name,
            "path": file.display().to_string(),
            "mime": mime(&name),
            "size": bytes.len(),
            "base64": STANDARD.encode(bytes),
        }));
    }
    Ok(Value::Array(files))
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

fn stamp() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis()).unwrap_or_default()
}

fn plain_name(asked: &str) -> String {
    let cleaned: String =
        asked.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).collect();
    let cleaned = cleaned.trim_matches(['.', '-']).to_owned();
    if cleaned.is_empty() { format!("file-{}", stamp()) } else { cleaned }
}

pub fn save(folder: &Path, name: &str, base64: &str) -> Result<PathBuf, String> {
    let bytes = STANDARD.decode(base64.trim()).map_err(|error| format!("The file is not valid base64: {error}"))?;
    std::fs::create_dir_all(folder).map_err(|error| format!("Could not create {}: {error}", folder.display()))?;
    let path = folder.join(plain_name(name));
    std::fs::write(&path, bytes).map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_under_a_shared_folder_are_read_and_the_total_is_limited() {
        let shared_dir = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let other = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let inside = shared_dir.path().join("a.png");
        let outside = other.path().join("b.txt");
        std::fs::write(&inside, b"png").unwrap_or_default();
        std::fs::write(&outside, b"txt").unwrap_or_default();
        let roots = vec![shared_dir.path().to_path_buf()];
        let read = upload(&[inside.display().to_string()], &roots, 1024).unwrap_or_default();
        assert_eq!(read[0]["name"], "a.png");
        assert_eq!(read[0]["mime"], "image/png");
        assert_eq!(read[0]["size"], 3);
        assert_eq!(read[0]["base64"], STANDARD.encode(b"png"));
        let refused = upload(&[outside.display().to_string()], &roots, 1024);
        assert!(refused.is_err_and(|error| error.contains("not in a folder shared")));
        assert!(upload(&["relative.txt".to_owned()], &roots, 1024).is_err());
        assert!(upload(&[inside.display().to_string()], &roots, 2).is_err_and(|error| error.contains("MB")));
        assert!(upload(&[], &roots, 1024).is_err());
    }

    #[test]
    fn a_saved_file_keeps_a_plain_name_inside_the_folder() {
        let folder = tempfile::tempdir().unwrap_or_else(|_| unreachable!());
        let path = save(folder.path(), "../../etc/x.gif", &STANDARD.encode(b"gif")).unwrap_or_default();
        assert_eq!(path.parent(), Some(folder.path()));
        assert_eq!(std::fs::read(&path).unwrap_or_default(), b"gif");
        assert!(save(folder.path(), "x", "!!").is_err());
        let unnamed = save(folder.path(), "..", &STANDARD.encode(b"a")).unwrap_or_default();
        assert!(unnamed.file_name().is_some_and(|name| name.to_string_lossy().starts_with("file-")));
    }
}
