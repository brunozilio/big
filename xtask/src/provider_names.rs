use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const FOLDERS: [&str; 2] = ["content/connectors", "content/providers"];

const NOT_A_PROVIDER: [&str; 2] = ["mcp", "quick"];

const KNOWN: [&str; 33] = [
    "anthropic",
    "antigravity",
    "atlassian",
    "aws",
    "azure",
    "bedrock",
    "bitbucket",
    "chatgpt",
    "claude",
    "codex",
    "copilot",
    "datadog",
    "deepseek",
    "duckduckgo",
    "figma",
    "gemini",
    "github",
    "gitlab",
    "gpt",
    "grok",
    "jira",
    "kiro",
    "llamacpp",
    "mistral",
    "ollama",
    "openai",
    "openrouter",
    "qwen",
    "sonarqube",
    "vertex",
    "veracode",
    "xai",
    "zephyr",
];

const ANY: &str = "*";

const EXCEPTIONS: [(&str, &str); 9] = [
    ("config.toml", "claude"),
    ("content/prompts/auto-mode.md", "aws"),
    ("content/prompts/auto-mode.md", "azure"),
    ("content/prompts/auto-mode.md", "codex"),
    ("content/prompts/system.js", "github"),
    ("content/tools/WebSearch.ts", "duckduckgo"),
    ("crates/server/src/discover.rs", "github"),
    ("web/src/api/mock/", ANY),
    ("web/src/i18n/messages/mock.ts", ANY),
];

pub fn findings(root: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let names = names(root);
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    for folder in SPOKEN {
        text_files(&root.join(folder), &mut files);
    }
    files.push(root.join(CONFIG));
    files.retain(|file| file.is_file());
    let mut used = BTreeSet::new();
    let mut found = BTreeSet::new();
    for file in files {
        let shown = shown(root, &file);
        let source = std::fs::read_to_string(&file)?;
        let code = if shown.ends_with(".rs") {
            crate::test_blocks::without_test_modules(&source).map_err(|why| format!("{shown}: {why}"))?
        } else {
            source
        };
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for line in code.lines() {
            let lowered = line.to_ascii_lowercase();
            for name in names.iter().filter(|name| mentions(&lowered, name)) {
                if let Some(at) = excepted(&shown, name) {
                    used.insert(at);
                    continue;
                }
                let finding = format!("provider-name {shown}: {name}: {}", line.trim());
                let count = seen.entry(finding.clone()).or_default();
                *count += 1;
                found.insert(if *count == 1 { finding } else { format!("{finding} (#{count})") });
            }
        }
    }
    if root.join(CONFIG).is_file() {
        let stale = EXCEPTIONS.iter().enumerate().filter(|(at, _)| !used.contains(at));
        found.extend(
            stale.map(|(_, (path, name))| format!("provider-name {path}: {name}: this exception is no longer used")),
        );
    }
    Ok(found.into_iter().collect())
}

fn excepted(shown: &str, name: &str) -> Option<usize> {
    EXCEPTIONS.iter().position(|(path, allowed)| {
        let here = if path.ends_with('/') { shown.starts_with(path) } else { shown == *path };
        here && (*allowed == ANY || *allowed == name)
    })
}

fn names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = KNOWN.iter().map(|name| (*name).to_owned()).collect();
    for folder in FOLDERS {
        let Ok(entries) = std::fs::read_dir(root.join(folder)) else { continue };
        for entry in entries.flatten().filter(|entry| entry.path().is_dir()) {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !NOT_A_PROVIDER.contains(&name.as_str()) && !name.starts_with('.') {
                names.push(name);
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

const CONFIG: &str = "config.toml";

const SPOKEN: [&str; 13] = [
    "content/agents",
    "content/output-styles",
    "content/prompt-notes",
    "content/prompts",
    "content/repl",
    "content/schemas",
    "content/scripts",
    "content/sdk",
    "content/skills",
    "content/tool-notes",
    "content/tools",
    "content/workflows",
    "web/src",
];

const WRITTEN: [&str; 6] = ["css", "js", "json", "md", "ts", "tsx"];

fn is_test(path: &Path) -> bool {
    path.file_stem().is_some_and(|stem| stem.to_string_lossy().ends_with(".test"))
}

fn text_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            text_files(&path, files);
        } else if !is_test(&path) && path.extension().is_some_and(|ext| WRITTEN.iter().any(|known| ext == *known)) {
            files.push(path);
        }
    }
}

fn mentions(code: &str, name: &str) -> bool {
    let word = |byte: Option<&u8>| byte.is_some_and(|byte| byte.is_ascii_alphanumeric());
    code.match_indices(name)
        .any(|(at, _)| !word(code.as_bytes().get(at.wrapping_sub(1))) && !word(code.as_bytes().get(at + name.len())))
}

pub(crate) fn shown(root: &Path, file: &Path) -> String {
    let relative: PathBuf = file.strip_prefix(root).unwrap_or(file).components().collect();
    relative.to_string_lossy().replace('\\', "/")
}

pub(crate) fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !name.ends_with("tests") && name != "target" && !name.starts_with('.') {
                rust_files(&path, files);
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") && name != "build.rs" {
            files.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_named_in_the_platform_is_a_finding_and_a_longer_word_is_not() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join("content/connectors/acme")).expect("connector");
        std::fs::create_dir_all(root.path().join("content/connectors/mcp")).expect("protocol");
        std::fs::create_dir_all(root.path().join("crates/x/src")).expect("crate");
        let code = "fn a() { let _ = \"acme\"; let _ = \"acmes\"; let _ = \"mcp\"; }\n#[cfg(test)]\nmod tests { const X: &str = \"acme\"; }\n#[cfg(test)]\nfn helper() {}\nfn after() { let _ = \"Acme\"; }\nfn after() { let _ = \"Acme\"; }\n";
        std::fs::write(root.path().join("crates/x/src/lib.rs"), code).expect("lib");
        std::fs::write(root.path().join("crates/x/src/clean.rs"), "fn b() { let _ = \"acmes\"; }\n").expect("clean");
        assert_eq!(
            findings(root.path()).expect("findings"),
            [
                "provider-name crates/x/src/lib.rs: acme: fn a() { let _ = \"acme\"; let _ = \"acmes\"; let _ = \"mcp\"; }",
                "provider-name crates/x/src/lib.rs: acme: fn after() { let _ = \"Acme\"; }",
                "provider-name crates/x/src/lib.rs: acme: fn after() { let _ = \"Acme\"; } (#2)",
            ]
        );
    }

    #[test]
    fn every_text_the_product_speaks_is_read_but_not_a_plugin_s_folder_nor_a_test() {
        let root = tempfile::tempdir().expect("root");
        for (path, text) in [
            ("content/agents/a.ts", "export default `Ask Jira.`;"),
            ("content/tools/T.ts", "const at = \"github.test\";"),
            ("content/connectors/own/index.ts", "const name = \"github\";"),
            ("web/src/page.tsx", "const brand = 'Atlassian';"),
            ("web/src/page.test.tsx", "const brand = 'jira';"),
            ("web/src/api/mock/data.ts", "const sample = 'jira';"),
            ("config.toml", "host = \"duckduckgo.test\""),
        ] {
            let file = root.path().join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
            std::fs::write(file, text).expect("write");
        }
        let found = findings(root.path()).expect("findings");
        let named: Vec<String> = found
            .iter()
            .filter(|finding| !finding.ends_with("no longer used"))
            .map(|finding| finding.split(": ").take(2).collect::<Vec<_>>().join(": "))
            .collect();
        assert_eq!(
            named,
            [
                "provider-name config.toml: duckduckgo",
                "provider-name content/agents/a.ts: jira",
                "provider-name content/tools/T.ts: github",
                "provider-name web/src/page.tsx: atlassian",
            ]
        );
        assert!(found.iter().any(|finding| finding.ends_with("this exception is no longer used")), "{found:?}");
    }
}
