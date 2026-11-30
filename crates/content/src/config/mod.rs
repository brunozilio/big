mod schema;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub use schema::applied;

pub const EXPORT: &str = "config";
pub const FILE: &str = "config.toml";

pub fn files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    if super::mode() == super::Mode::Live
        && let Some(repository) = super::live_root().parent()
    {
        files.push(repository.join(FILE));
    }
    files.extend(super::home().map(|home| home.join(FILE)));
    files
}

pub fn built(section: &str) -> Map<String, Value> {
    brand::section(section).iter().map(|(key, value)| ((*key).to_owned(), Value::from(*value))).collect()
}

pub fn with_text(mut given: Map<String, Value>, section: &str, text: &str) -> Map<String, Value> {
    let (_, sections) = brand::pairs::values(text);
    for (_, pairs) in sections.into_iter().filter(|(name, _)| name == section) {
        given.extend(pairs.into_iter().map(|(key, value)| (key, Value::from(value))));
    }
    given
}

pub fn with_file(given: Map<String, Value>, section: &str, file: &Path) -> Map<String, Value> {
    match std::fs::read_to_string(file) {
        Ok(text) => with_text(given, section, &text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => given,
        Err(error) => {
            tracing::warn!(file = %file.display(), %error, "the configuration file could not be read");
            given
        }
    }
}

pub fn texts() -> Result<Vec<String>, String> {
    let mut texts = Vec::new();
    for file in files() {
        match std::fs::read_to_string(&file) {
            Ok(text) => texts.push(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", file.display())),
        }
    }
    Ok(texts)
}

pub fn subtable(space: &str, name: &str) -> String {
    format!("{space}.{name}")
}

pub fn platform(name: &str) -> bool {
    brand::SECTIONS.iter().any(|(section, _)| *section == name)
}

pub fn former(found: Map<String, Value>, space: &str, name: &str) -> Map<String, Value> {
    if found.is_empty() || platform(name) {
        return Map::new();
    }
    let wanted = subtable(space, name);
    tracing::warn!(section = name, %wanted, "the [{name}] section of {FILE} is deprecated: move its keys to [{wanted}]");
    found
}

pub fn namespaced(read: &dyn Fn(&str) -> Map<String, Value>, space: &str, name: &str) -> Map<String, Value> {
    let mut given = former(read(name), space, name);
    given.extend(read(&subtable(space, name)));
    given
}

pub fn read(section: &str) -> Map<String, Value> {
    files().iter().fold(built(section), |given, file| with_file(given, section, file))
}

#[cfg(test)]
mod tests;
