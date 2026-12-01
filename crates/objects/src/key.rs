use std::fmt;
use std::path::{Path, PathBuf};

use crate::{Failure, Result};

const MOST_BYTES: usize = 900;
const MOST_NAME: usize = 180;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(String);

fn is_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment.chars().any(|letter| letter.is_control() || letter == '\\')
}

fn is_space(segment: &str) -> bool {
    let plain = |letter: char| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '-';
    !segment.is_empty() && segment.chars().all(plain)
}

impl Key {
    pub fn new(text: impl Into<String>) -> Result<Key> {
        let text = text.into();
        let mut segments = text.split('/');
        let space = segments.next().is_some_and(is_space);
        let rest: Vec<&str> = segments.collect();
        if space && !rest.is_empty() && rest.iter().all(|segment| is_segment(segment)) && text.len() <= MOST_BYTES {
            return Ok(Key(text));
        }
        Err(Failure::Permanent(format!("{text:?} is not a valid object key")))
    }

    pub fn of(space: &str, parts: &[&str]) -> Result<Key> {
        if parts.iter().any(|part| part.contains('/')) {
            return Err(Failure::Permanent(format!("{parts:?} has a part that is not one name")));
        }
        Key::new(format!("{space}/{}", parts.join("/")))
    }

    pub fn in_path(path: &Path, space: &str) -> Option<Key> {
        let parts: Vec<&str> = path.iter().filter_map(|part| part.to_str()).collect();
        let at = parts.iter().rposition(|part| *part == space)?;
        let tail = &parts[at + 1..];
        (!tail.is_empty()).then(|| Key::of(space, tail).ok()).flatten()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn space(&self) -> &str {
        self.0.split('/').next().unwrap_or_default()
    }

    pub fn name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }

    pub fn within(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        path.extend(self.0.split('/'));
        path
    }
}

impl fmt::Display for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

pub fn hexadecimal(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|letter| letter.is_ascii_hexdigit())
}

pub fn file_name(name: &str, otherwise: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base
        .chars()
        .map(|letter| if letter.is_alphanumeric() || ".-_ ".contains(letter) { letter } else { '_' })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.trim_matches('.').is_empty() {
        return otherwise.to_owned();
    }
    if cleaned.len() <= MOST_NAME {
        return cleaned.to_owned();
    }
    shortened(cleaned)
}

fn shortened(name: &str) -> String {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if extension.len() <= 16 => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let room = MOST_NAME.saturating_sub(extension.len());
    let end = (0..=room.min(stem.len())).rev().find(|at| stem.is_char_boundary(*at)).unwrap_or(0);
    format!("{}{extension}", &stem[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_never_leaves_its_space() {
        for good in ["attachments/ab/nota 1.txt", "a/b", "browser-files/x/ação.png", "attachments/ab/trace (1).zip"] {
            assert!(Key::new(good).is_ok(), "{good}");
        }
        let bad = ["", "a", "/a/b", "a//b", "a/../b", "a/./b", "a/b/", ".objects/x", "A/b", "a/b\\c", "a/b\n", "a b/c"];
        for bad in bad {
            assert!(Key::new(bad).is_err(), "{bad:?}");
        }
        assert!(Key::new(format!("a/{}", "x".repeat(MOST_BYTES))).is_err());
        assert!(Key::of("a", &["b", "../c"]).is_err());
        let key = Key::of("a", &["b", "c.txt"]).expect("key");
        assert_eq!((key.space(), key.name(), key.within(Path::new("/d"))), ("a", "c.txt", PathBuf::from("/d/a/b/c.txt")));
    }

    #[test]
    fn a_name_is_cleaned_and_cut_keeping_its_extension() {
        assert_eq!(file_name("../../etc/passwd", "file"), "passwd");
        assert_eq!(file_name("..", "file"), "file");
        assert_eq!(file_name("a:b\"c.png", "file"), "a_b_c.png");
        let long = file_name(&format!("{}.png", "é".repeat(300)), "file");
        assert!(long.len() <= MOST_NAME && long.ends_with(".png"), "{long}");
    }

    #[test]
    fn the_key_of_a_path_from_another_server_is_found_by_its_tail() {
        let key = Key::in_path(Path::new("/var/other/attachments/ab12/nota.txt"), "attachments");
        assert_eq!(key.as_ref().map(Key::as_str), Some("attachments/ab12/nota.txt"));
        assert_eq!(Key::in_path(Path::new("/var/attachments"), "attachments"), None);
        assert_eq!(Key::in_path(Path::new("/var/attachments/../x"), "attachments"), None);
    }
}
