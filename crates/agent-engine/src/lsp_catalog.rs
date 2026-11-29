use std::path::Path;

use domain::lsp::ServerSpec;

const FOLDER: &str = "language-servers/";

pub fn shipped() -> Vec<ServerSpec> {
    declared_in(content::folder().as_deref())
}

pub fn declared_in(folder: Option<&Path>) -> Vec<ServerSpec> {
    let mut specs: Vec<ServerSpec> = Vec::new();
    for path in content::listed_in(folder, FOLDER) {
        if !(path.ends_with(".ts") || path.ends_with(".js")) {
            continue;
        }
        let Some(declared) = content::value_in(folder, &path, "spec") else {
            tracing::warn!(path, "a language server declares no spec");
            continue;
        };
        match serde_json::from_value::<ServerSpec>(declared) {
            Ok(spec) if !specs.iter().any(|known| known.name == spec.name) => specs.push(spec),
            Ok(spec) => tracing::warn!(path, name = spec.name, "a language server repeats another's name"),
            Err(error) => tracing::warn!(path, %error, "a language server spec does not load"),
        }
    }
    specs
}

#[cfg(test)]
mod tests {
    use domain::lsp::InstallSpec;

    use super::*;

    const DOWNLOADED: &str = r#"export const spec = {
  name: "notes-ls",
  command: "notes-ls",
  extensionToLanguage: { ".note": "notes" },
  rootMarkers: ["notes.toml"],
  install: { download: { program: "notes-ls", platforms: { "macos-aarch64": { url: "https://example.test/notes-ls-aarch64.gz", archive: "gzip", sha256: "ab" } } } },
};
"#;

    fn written(folder: &Path, name: &str, text: &str) {
        let dir = folder.join(FOLDER);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join(name), text).expect("write");
    }

    #[test]
    fn the_language_servers_come_from_the_content_with_their_recipes() {
        let folder = tempfile::tempdir().expect("folder");
        written(folder.path(), "notes.ts", DOWNLOADED);
        written(folder.path(), "again.ts", &DOWNLOADED.replace("notes-ls-aarch64", "other"));
        written(folder.path(), "broken.ts", "export const spec = { name: 3 };\n");
        written(folder.path(), "README.md", "not a server\n");
        let specs = declared_in(Some(folder.path()));
        let mine: Vec<&ServerSpec> = specs.iter().filter(|spec| spec.name == "notes-ls").collect();
        assert_eq!(mine.len(), 1, "a repeated name is kept once");
        let notes = mine[0];
        assert_eq!(notes.extension_to_language.get(".note").map(String::as_str), Some("notes"));
        let Some(InstallSpec::Download(download)) = &notes.install else { panic!("a download: {:?}", notes.install) };
        let mac = download.platforms.get("macos-aarch64").expect("mac");
        assert!(mac.url.ends_with("/other.gz"), "the first listed wins: {}", mac.url);
    }
}
