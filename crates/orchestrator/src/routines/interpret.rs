use std::path::Path;

use domain::Language;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::schedules::Cron;

const FILE: &str = "routines/interpret.ts";
const EXPORT: &str = "interpret";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interpreted {
    pub cron: String,
    #[serde(default)]
    pub zone: Option<String>,
    #[serde(default)]
    pub business_days: bool,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Understood {
    Read(Interpreted),
    Unclear,
    Missing,
}

impl Understood {
    pub fn read(self) -> Option<Interpreted> {
        match self {
            Self::Read(found) => Some(found),
            Self::Unclear | Self::Missing => None,
        }
    }
}

pub fn interprets_in(root: Option<&Path>) -> bool {
    content::user_text(root, FILE).is_some() || content::builtin_text(FILE).is_some()
}

pub fn interprets() -> bool {
    interprets_in(content::folder().as_deref())
}

fn checked(found: Value) -> Option<Interpreted> {
    let mut read: Interpreted = serde_json::from_value(found).ok()?;
    read.cron = read.cron.split_whitespace().collect::<Vec<_>>().join(" ");
    Cron::parse(&read.cron).ok()?;
    read.zone = read.zone.map(|zone| zone.trim().to_owned()).filter(|zone| !zone.is_empty());
    if let Some(zone) = &read.zone {
        jiff::tz::TimeZone::get(zone).ok()?;
    }
    Some(read)
}

pub fn understood_in(root: Option<&Path>, text: &str, language: Language) -> Understood {
    if !interprets_in(root) {
        return Understood::Missing;
    }
    let asked = json!({ "phrase": text, "language": language.code() });
    let found = content::call_in(root, FILE, EXPORT, &asked).and_then(checked);
    found.map_or(Understood::Unclear, Understood::Read)
}

pub fn understood(text: &str, language: Language) -> Understood {
    understood_in(content::folder().as_deref(), text, language)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const RULE: &str = r#"export function interpret({ phrase, language }) {
        if (phrase === "bad") return { cron: "0 9 * *", summary: "x" };
        if (phrase === "elsewhere") return { cron: "0 9 * * 1", zone: "Mars/Base", summary: "x" };
        if (phrase !== "weekly") return null;
        return { cron: "  0  7 * * 2 ", zone: " ", businessDays: true, summary: `tuesday ${language}` };
    }"#;

    pub(crate) fn ruled() -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(folder.path().join("routines")).expect("dir");
        std::fs::write(folder.path().join(FILE), RULE).expect("rule");
        folder
    }

    #[test]
    fn what_the_content_reads_is_checked_before_it_is_shown() {
        let folder = ruled();
        let read = |text: &str| understood_in(Some(folder.path()), text, Language::Portuguese);
        let found = read("weekly").read().expect("read");
        assert_eq!((found.cron.as_str(), found.zone, found.business_days), ("0 7 * * 2", None, true));
        assert_eq!(found.summary, "tuesday pt-BR");
        assert_eq!(read("bad"), Understood::Unclear, "a cron that is not one is not offered");
        assert_eq!(read("elsewhere"), Understood::Unclear, "a zone that is not one is not dropped in silence");
        assert_eq!(read("whenever"), Understood::Unclear);
        assert!(interprets_in(Some(folder.path())));
    }
}
