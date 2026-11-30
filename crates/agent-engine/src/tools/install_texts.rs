use domain::Language;
use serde_json::Value;

use super::Effect;

pub fn said(value: &Value, language: Language) -> Option<String> {
    let spoken = |code: &str| value.get(code).and_then(Value::as_str);
    let text = value.as_str().or_else(|| spoken(language.code())).or_else(|| spoken(Language::English.code()))?;
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

pub fn removal(language: Language, plugin: &str, name: &str, why: Option<&str>) -> String {
    let removed = language.pick(
        format!("remove the install {name} of the plugin {plugin}"),
        format!("eliminar la instalación {name} del plugin {plugin}"),
        format!("remover a instalação {name} do plugin {plugin}"),
    );
    why.map_or_else(|| removed.clone(), |why| format!("{removed}: {why}"))
}

pub fn changes(effects: &[Effect]) -> Vec<&str> {
    let texts = effects.iter().filter_map(|effect| match effect {
        Effect::Install { what, .. } | Effect::Uninstall { what, .. } => Some(what.as_str()),
        _ => None,
    });
    texts.collect()
}

pub fn first(language: Language, changes: &[&str], summary: &str) -> String {
    let (first, then) = language.pick(("First", "then"), ("Primero", "y después"), ("Primeiro", "e depois"));
    format!("{first} {}\n{then} {summary}", changes.join(&format!("\n{then} ")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_text_is_read_in_the_session_s_language_or_in_english() {
        let spoken = json!({ "en": "install x", "es": "instalar x" });
        assert_eq!(said(&spoken, Language::Spanish).as_deref(), Some("instalar x"));
        assert_eq!(said(&spoken, Language::Portuguese).as_deref(), Some("install x"));
        assert_eq!(said(&json!("plain"), Language::Portuguese).as_deref(), Some("plain"));
        assert!(said(&json!({ "fr": "x" }), Language::English).is_none() && said(&json!(" "), Language::English).is_none());
    }

    #[test]
    fn a_removal_says_what_is_removed_in_every_language_whatever_the_plugin_adds() {
        let said = Language::ALL.map(|language| removal(language, "echoes", "alpha", None));
        assert_eq!(
            said,
            [
                "remove the install alpha of the plugin echoes",
                "eliminar la instalación alpha del plugin echoes",
                "remover a instalação alpha do plugin echoes",
            ]
        );
        assert_eq!(
            removal(Language::English, "echoes", "alpha", Some("it is broken")),
            "remove the install alpha of the plugin echoes: it is broken"
        );
        let effects = [
            Effect::Uninstall { plugin: "echoes".into(), name: "alpha".into(), what: "remover alpha".into() },
            Effect::Install { plugin: "echoes".into(), name: "beta".into(), what: "instalar beta".into() },
            Effect::Net { host: None },
        ];
        assert_eq!(
            first(Language::Portuguese, &changes(&effects), "a.txt"),
            "Primeiro remover alpha\ne depois instalar beta\ne depois a.txt"
        );
        assert_eq!(first(Language::Spanish, &["instalar x"], "a"), "Primero instalar x\ny después a");
        assert_eq!(first(Language::English, &["install x"], "a"), "First install x\nthen a");
    }
}
