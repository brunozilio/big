pub mod live;
pub mod pairs;
pub mod tenants;

include!(concat!(env!("OUT_DIR"), "/brand.rs"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Image {
    pub bytes: &'static [u8],
    pub mime: &'static str,
}

impl Image {
    pub fn is_png(&self) -> bool {
        self.mime == "image/png"
    }
}

pub fn env(key: &str) -> String {
    format!("{ENV}_{key}")
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn user_agent() -> String {
    let token = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let name: String = NAME.split_whitespace().collect::<Vec<_>>().join("-");
    let named = if !name.is_empty() && name.chars().all(token) { name.as_str() } else { COMMAND };
    format!("{named}/{VERSION}")
}

pub fn section(name: &str) -> &'static [(&'static str, &'static str)] {
    live::section(name)
        .or_else(|| SECTIONS.iter().find(|(section, _)| *section == name).map(|(_, pairs)| *pairs))
        .unwrap_or(&[])
}

const SPOKEN: [&str; 1] = ["artifacts"];

fn configured(template: &str) -> String {
    SPOKEN.iter().fold(template.to_owned(), |text, name| {
        section(name).iter().fold(text, |text, (key, value)| text.replace(&format!("{{{{{name}.{key}}}}}"), value))
    })
}

pub fn text(template: &str) -> String {
    if !template.contains("{{") {
        return template.to_owned();
    }
    [
        ("{{NAME}}", NAME),
        ("{{COMMAND}}", COMMAND),
        ("{{DIR}}", DIR),
        ("{{INSTRUCTIONS}}", INSTRUCTIONS),
        ("{{LOCAL_INSTRUCTIONS}}", LOCAL_INSTRUCTIONS),
        ("{{ENV}}", ENV),
        ("{{COMPANY}}", COMPANY),
    ]
    .iter()
    .fold(configured(template), |text, (placeholder, value)| text.replace(placeholder, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_derive_from_the_command() {
        assert_eq!(DIR, format!(".{COMMAND}"));
        assert_eq!(ENV, COMMAND.to_ascii_uppercase().replace('-', "_"));
        assert_eq!(INSTRUCTIONS, format!("{ENV}.md"));
        assert_eq!(env("PROJECT_DIR"), format!("{ENV}_PROJECT_DIR"));
    }

    #[test]
    fn the_logo_and_favicon_are_a_png_or_an_svg() {
        for image in [LOGO, FAVICON] {
            let svg = String::from_utf8_lossy(image.bytes).contains("<svg");
            assert_eq!(image.is_png(), image.bytes.starts_with(b"\x89PNG"));
            assert_eq!(image.mime == "image/svg+xml", svg);
        }
    }

    #[test]
    fn the_user_agent_is_the_product_and_its_version_in_characters_a_header_takes() {
        let agent = user_agent();
        assert!(agent.ends_with(&format!("/{VERSION}")));
        assert!(agent.chars().all(|c| c.is_ascii_graphic()), "{agent}");
    }

    #[test]
    fn a_section_lists_its_pairs_and_an_unknown_one_is_empty() {
        assert!(section("server").iter().any(|(key, _)| *key == "port"));
        assert!(section("nope").is_empty());
    }

    #[test]
    fn a_text_names_what_the_configuration_lets_an_artifact_load_and_no_other_setting() {
        let filled = text("{{artifacts.styles}} {{web.user_agent}}");
        assert_eq!(filled, format!("{} {{{{web.user_agent}}}}", artifacts::STYLES));
    }

    #[test]
    fn placeholders_are_filled_and_other_braces_kept() {
        let filled = text("Run `{{COMMAND}} login`; {{NAME}} reads {{DIR}}/{{INSTRUCTIONS}}. {x}");
        assert_eq!(filled, format!("Run `{COMMAND} login`; {NAME} reads {DIR}/{INSTRUCTIONS}. {{x}}"));
        assert_eq!(text("plain"), "plain");
    }
}

#[cfg(test)]
mod literal_tests {
    #[test]
    fn each_name_is_also_a_literal() {
        const JOINED: &str = concat!(name!(), " ", command!(), " ", dir!(), " ", env_prefix!());
        assert_eq!(JOINED, format!("{} {} {} {}", super::NAME, super::COMMAND, super::DIR, super::ENV));
    }
}
