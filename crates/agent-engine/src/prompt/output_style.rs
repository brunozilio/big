use domain::Language;
use serde_json::{Value, json};

const FOLDER: &str = "output-styles/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputStyle {
    pub key: String,
    pub name: String,
    pub description: String,
    pub body: String,
    pub turn_reminder: Option<String>,
    names: Value,
    descriptions: Value,
}

impl OutputStyle {
    fn parse(key: &str, text: &str) -> Option<Self> {
        let (front, body) = super::markdown::frontmatter(text).ok()?;
        let field = |name: &str| front.get(name).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty());
        Some(Self {
            key: key.to_owned(),
            name: field("name").unwrap_or(key).to_owned(),
            description: field("description").unwrap_or_default().to_owned(),
            body: body.trim().to_owned(),
            turn_reminder: field("turn-reminder").map(str::to_owned),
            names: front["names"].clone(),
            descriptions: front["descriptions"].clone(),
        })
    }

    pub fn shown(&self, language: Language) -> Value {
        let said = |texts: &Value, plain: &str| texts[language.code()].as_str().unwrap_or(plain).to_owned();
        json!({
            "key": self.key,
            "name": said(&self.names, &self.name),
            "description": said(&self.descriptions, &self.description),
        })
    }

    pub fn system(&self) -> String {
        format!("\n\n# Output Style: {}\n{}", self.name, self.body)
    }
}

pub fn all() -> Vec<OutputStyle> {
    content::builtin_files(FOLDER)
        .into_iter()
        .filter_map(|(path, _)| path.strip_prefix(FOLDER)?.strip_suffix(".md"))
        .filter_map(find)
        .collect()
}

pub fn find(key: &str) -> Option<OutputStyle> {
    let plain = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain {
        return None;
    }
    let text = content::source(&format!("{FOLDER}{key}.md"))?;
    OutputStyle::parse(key, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_style_is_listed_with_a_name_and_a_description() {
        let listed = all();
        assert_eq!(listed.len(), content::builtin_files(FOLDER).len());
        for style in listed {
            assert!(!style.name.is_empty() && !style.description.is_empty(), "{}", style.key);
            assert!(style.system().starts_with(&format!("\n\n# Output Style: {}\n", style.name)), "{}", style.key);
            assert_eq!(find(&style.key).map(|found| found.name), Some(style.name));
        }
    }

    #[test]
    fn a_style_reads_its_name_its_description_and_its_reminder() {
        let text = "---\nname: Brief\ndescription: Says less.\nturn-reminder: Be brief.\n---\n\nSay less.\n";
        let style = OutputStyle::parse("brief", text).expect("a style");
        assert_eq!((style.name.as_str(), style.description.as_str()), ("Brief", "Says less."));
        assert_eq!(style.turn_reminder.as_deref(), Some("Be brief."));
        assert_eq!(style.system(), "\n\n# Output Style: Brief\nSay less.");
        let plain = OutputStyle::parse("plain", "---\nname: Plain\n---\n\nAs is.\n").expect("a style");
        assert!(plain.turn_reminder.is_none());
    }

    #[test]
    fn a_style_shows_the_text_it_declares_for_the_language_and_keeps_its_own_for_the_rest() {
        let text = "---\nname: Brief\ndescription: Says less.\nnames:\n  pt-BR: Breve\ndescriptions:\n  pt-BR: Diz menos.\n---\n\nSay less.\n";
        let style = OutputStyle::parse("brief", text).expect("a style");
        let shown = style.shown(Language::Portuguese);
        assert_eq!(shown, json!({ "key": "brief", "name": "Breve", "description": "Diz menos." }));
        let shown = style.shown(Language::Spanish);
        assert_eq!(shown, json!({ "key": "brief", "name": "Brief", "description": "Says less." }));
        assert!(style.system().contains("# Output Style: Brief"), "the model reads one name in every language");
    }

    #[test]
    fn an_unknown_or_unsafe_key_finds_nothing() {
        assert!(find("nope").is_none());
        assert!(find("../system").is_none());
        assert!(find("").is_none());
    }
}
