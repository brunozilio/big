pub fn slash_name(text: &str) -> Option<&str> {
    let text = text.trim().strip_prefix('/')?;
    let name = text.split_whitespace().next()?;
    let command_like = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '?'));
    command_like.then_some(name)
}

pub fn mistyped_slash(text: &str) -> Option<&str> {
    if slash_name(text).is_some() {
        return None;
    }
    let text = text.trim().strip_prefix('/')?;
    let word = text.split_whitespace().next().unwrap_or_default();
    (!word.contains('/')).then_some(word)
}

pub fn closest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let name = name.to_ascii_lowercase();
    let allowed = (name.chars().count() / 3).clamp(1, 3);
    known
        .into_iter()
        .map(|candidate| (distance(&name, &candidate.to_ascii_lowercase()), candidate))
        .filter(|(distance, _)| *distance <= allowed)
        .min_by_key(|(distance, candidate)| (*distance, name.len().abs_diff(candidate.len())))
        .map(|(_, candidate)| candidate)
}

pub fn nearest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let name = name.to_ascii_lowercase();
    known
        .into_iter()
        .min_by_key(|candidate| (distance(&name, &candidate.to_ascii_lowercase()), name.len().abs_diff(candidate.len())))
}

pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut table = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in table.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in table[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (table[i - 1][j] + 1).min(table[i][j - 1] + 1).min(table[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(table[i - 2][j - 2] + 1);
            }
            table[i][j] = best;
        }
    }
    table[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_command_shaped_first_word_is_a_slash_name() {
        assert_eq!(slash_name("/mode sideways"), Some("mode"));
        assert_eq!(slash_name("  /plugin:review now"), Some("plugin:review"));
        assert_eq!(slash_name("/mcp__board__search bugs"), Some("mcp__board__search"));
        assert_eq!(slash_name("/Users/me/notes.txt what is this?"), None, "a path is a prompt");
        assert_eq!(slash_name("/"), None);
        assert_eq!(slash_name("fix /tmp"), None);
    }

    #[test]
    fn a_slash_that_is_neither_a_command_nor_a_path_is_a_mistyped_command() {
        assert_eq!(mistyped_slash("/mode'l"), Some("mode'l"));
        assert_eq!(mistyped_slash("/"), Some(""));
        assert_eq!(mistyped_slash("  / "), Some(""));
        assert_eq!(mistyped_slash("/model"), None, "a command-shaped name is handled as a command");
        assert_eq!(mistyped_slash("/Users/me/notes.txt what is this?"), None, "a path is a prompt");
        assert_eq!(mistyped_slash("fix /tmp"), None);
    }

    #[test]
    fn a_typo_finds_the_nearest_name_and_nonsense_finds_none() {
        let known = ["model", "mode", "memory", "compact", "resume"];
        assert_eq!(closest("modle", known), Some("model"));
        assert_eq!(closest("Compcat", known), Some("compact"));
        assert_eq!(closest("resum", known), Some("resume"));
        assert_eq!(closest("zzzzzz", known), None);
    }
}
