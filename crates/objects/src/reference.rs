use std::fmt;

use crate::Key;

const SCHEME: &str = "object://";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reference(pub Key);

fn plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-_~/".contains(&byte)
}

impl fmt::Display for Reference {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(SCHEME)?;
        let text = self.0.as_str();
        for (at, byte) in text.bytes().enumerate() {
            let inner_dot = byte == b'.' && text.as_bytes().get(at + 1).is_some_and(|next| plain(*next));
            if plain(byte) || inner_dot {
                write!(formatter, "{}", char::from(byte))?;
            } else {
                write!(formatter, "%{byte:02X}")?;
            }
        }
        Ok(())
    }
}

fn decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = text.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(pair, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

impl Reference {
    pub fn parse(text: &str) -> Option<Reference> {
        let rest = text.trim().strip_prefix(SCHEME)?;
        Key::new(decoded(rest)?).ok().map(Reference)
    }
}

pub fn find_all(text: &str) -> Vec<Reference> {
    let mut found: Vec<Reference> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(SCHEME) {
        let tail = &rest[at + SCHEME.len()..];
        let end = tail.find(|letter: char| !(letter.is_ascii_alphanumeric() || "-._~/%".contains(letter)));
        let token = tail[..end.unwrap_or(tail.len())].trim_end_matches(['.', '/']);
        if let Some(reference) = Reference::parse(&format!("{SCHEME}{token}"))
            && !found.contains(&reference)
        {
            found.push(reference);
        }
        rest = &tail[token.len()..];
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_is_one_word_that_reads_back_to_its_key() {
        for name in ["nota.txt", "meu anexo (1).png", "ação.zip", "a%b.txt", "v1.2.tar.gz", "fim."] {
            let reference = Reference(Key::of("attachments", &["ab12", name]).expect("key"));
            let written = reference.to_string();
            assert!(written.starts_with("object://attachments/ab12/") && !written.contains(' '), "{written}");
            assert_eq!(Reference::parse(&written), Some(reference));
        }
        for wrong in ["object://", "object://a", "object://a/../b", "attachments/ab/c", "object://a/%zz", "object://a/%"] {
            assert_eq!(Reference::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn every_reference_in_a_text_is_found_once_without_the_punctuation_after_it() {
        let one = Reference(Key::of("attachments", &["ab", "meu anexo.png"]).expect("key"));
        let two = Reference(Key::of("attachments", &["cd", "b.txt"]).expect("key"));
        let text = format!("veja {one}, {two}. De novo: ({one})\n- {two}\nobject:// nada");
        assert_eq!(find_all(&text), [one, two]);
    }
}
