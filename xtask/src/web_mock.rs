use std::path::{Path, PathBuf};

const SCREENS: &str = "web/src";
const API_LAYER: &str = "web/src/api";
const CALLS: [&str; 4] = ["request", "fetch", "new EventSource", "new WebSocket"];
const ROUTE_STARTS: [&str; 3] = ["'/api/", "\"/api/", "`/api/"];

pub fn findings(root: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut files = Vec::new();
    script_files(&root.join(SCREENS), &mut files);
    let mut found = Vec::new();
    for file in files {
        let shown = shown(root, &file);
        if shown.starts_with(API_LAYER) {
            continue;
        }
        if let Some(reason) = reaches_server(&std::fs::read_to_string(&file)?) {
            found.push(format!(
                "web-mock {shown}: {reason}; go through api() so the mock answers it too (web/src/api/contract.ts and web/src/api/mock)"
            ));
        }
    }
    Ok(found)
}

fn reaches_server(source: &str) -> Option<&'static str> {
    if ROUTE_STARTS.iter().any(|start| source.contains(start)) {
        return Some("names a server route");
    }
    CALLS.iter().find(|call| calls(source, call)).map(|_| "calls the server directly")
}

fn calls(source: &str, name: &str) -> bool {
    source.match_indices(name).any(|(at, _)| {
        let before = source[..at].chars().next_back();
        let after = source[at + name.len()..].chars().next();
        let starts_word = before.is_none_or(|letter| !(letter.is_alphanumeric() || letter == '_' || letter == '.'));
        starts_word && matches!(after, Some('(' | '<'))
    })
}

fn shown(root: &Path, file: &Path) -> String {
    let relative: PathBuf = file.strip_prefix(root).unwrap_or(file).components().collect();
    relative.to_string_lossy().replace('\\', "/")
}

fn script_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            script_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "ts" || ext == "tsx") {
            files.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_that_calls_or_names_the_server_is_caught() {
        assert_eq!(reaches_server("request('GET', PATH)"), Some("calls the server directly"));
        assert_eq!(reaches_server("await request<Me>('GET', x)"), Some("calls the server directly"));
        assert_eq!(reaches_server("fetch(source)"), Some("calls the server directly"));
        assert_eq!(reaches_server("const s = new EventSource(url)"), Some("calls the server directly"));
        assert_eq!(reaches_server("const PATH = '/api/teams'"), Some("names a server route"));
        assert_eq!(reaches_server("x(`/api/items/${id}`)"), Some("names a server route"));
    }

    #[test]
    fn a_screen_that_goes_through_the_api_passes() {
        assert_eq!(reaches_server("api().teams().then(set)"), None);
        assert_eq!(reaches_server("const requested = 1; onRequest(x); api.request(x)"), None);
        assert_eq!(reaches_server("prefetch(x); refetch<T>(y)"), None);
    }
}
