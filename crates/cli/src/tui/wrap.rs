use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for word in paragraph.split_inclusive(' ') {
            let size = word.trim_end().width();
            if used > 0 && used + size > width {
                lines.push(std::mem::take(&mut line).trim_end().to_owned());
                used = 0;
            }
            if size > width {
                for c in word.chars() {
                    let w = c.width().unwrap_or(0);
                    if used + w > width {
                        lines.push(std::mem::take(&mut line));
                        used = 0;
                    }
                    line.push(c);
                    used += w;
                }
            } else {
                line.push_str(word);
                used += word.width();
            }
        }
        lines.push(line.trim_end().to_owned());
    }
    lines
}

pub fn plain(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\t' => shown.push_str("    "),
            '\u{1b}' if chars.as_str().starts_with('[') => {
                chars.next();
                let _ = chars.find(|c| c.is_ascii_alphabetic());
            }
            c if c.is_control() && c != '\n' => {}
            c => shown.push(c),
        }
    }
    shown
}

pub fn clip(text: &str, width: usize) -> String {
    let lines = wrap(text, width);
    if lines.len() <= 1 {
        return lines.into_iter().next().unwrap_or_default();
    }
    let mut first = wrap(text, width.saturating_sub(1)).into_iter().next().unwrap_or_default();
    first.push('…');
    first
}

pub fn wrap_line(line: Line<'static>, width: usize) -> Vec<Line<'static>> {
    let width = width.max(1);
    let mut rows: Vec<Vec<(String, Style)>> = Vec::new();
    let mut row: Vec<(String, Style)> = Vec::new();
    let mut used = 0;
    let push = |row: &mut Vec<(String, Style)>, text: &str, style: Style| match row.last_mut() {
        Some((last, kept)) if *kept == style => last.push_str(text),
        _ => row.push((text.to_owned(), style)),
    };
    for span in &line.spans {
        for word in span.content.split_inclusive(' ') {
            let size = word.trim_end().width();
            if used > 0 && used + size > width {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }
            if size > width {
                for c in word.chars() {
                    let w = c.width().unwrap_or(0);
                    if used + w > width {
                        rows.push(std::mem::take(&mut row));
                        used = 0;
                    }
                    push(&mut row, c.encode_utf8(&mut [0; 4]), span.style);
                    used += w;
                }
            } else {
                push(&mut row, word, span.style);
                used += word.width();
            }
        }
    }
    rows.push(row);
    rows.into_iter()
        .map(|row| {
            let mut spans: Vec<Span<'static>> =
                row.into_iter().map(|(text, style)| Span::styled(text, style)).collect();
            if let Some(last) = spans.last_mut() {
                let trimmed = last.content.trim_end().to_owned();
                last.content = trimmed.into();
            }
            Line::from(spans).style(line.style)
        })
        .collect()
}

pub fn layout(text: &str, cursor: usize, width: usize) -> (Vec<String>, (usize, usize)) {
    let width = width.max(1);
    let mut rows = vec![String::new()];
    let mut used = 0;
    let mut at = (0, 0);
    for (offset, c) in text.char_indices() {
        if offset == cursor {
            at = (rows.len() - 1, used.min(width - 1));
        }
        if c == '\n' {
            rows.push(String::new());
            used = 0;
            continue;
        }
        let w = c.width().unwrap_or(0);
        if used + w > width {
            rows.push(String::new());
            used = 0;
            if offset == cursor {
                at = (rows.len() - 1, 0);
            }
        }
        if let Some(row) = rows.last_mut() {
            row.push(c);
        }
        used += w;
    }
    if cursor >= text.len() {
        at = if used >= width { (rows.len(), 0) } else { (rows.len() - 1, used) };
        if used >= width {
            rows.push(String::new());
        }
    }
    (rows, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_prompt_wraps_and_the_cursor_follows() {
        assert_eq!(layout("", 0, 5), (vec![String::new()], (0, 0)));
        assert_eq!(layout("abcdefg", 7, 5), (vec!["abcde".into(), "fg".into()], (1, 2)));
        assert_eq!(layout("abcde", 5, 5), (vec!["abcde".into(), String::new()], (1, 0)), "a full row moves on");
        assert_eq!(layout("ab\ncd", 1, 5), (vec!["ab".into(), "cd".into()], (0, 1)));
        assert_eq!(layout("abcdefg", 5, 5).1, (1, 0), "on the first character of a wrapped row");
    }

    #[test]
    fn the_cursor_after_a_full_row_stays_inside_it() {
        assert_eq!(layout("abcde\u{301}", 5, 5).1, (0, 4), "before a combining mark");
        assert_eq!(layout("abcde\nf", 5, 5).1, (0, 4), "on the line break");
    }

    #[test]
    fn what_a_command_printed_is_shown_without_its_colours_and_with_its_indentation() {
        assert_eq!(plain("\u{1b}[1;31mred\u{1b}[0m\tend\r"), "red    end");
        assert_eq!(plain("a\nb"), "a\nb");
    }

    #[test]
    fn words_move_to_the_next_line_and_long_ones_break() {
        assert_eq!(wrap("the quick brown fox", 9), ["the quick", "brown fox"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("one\n\ntwo", 10), ["one", "", "two"]);
        assert_eq!(wrap("日本語の文", 4), ["日本", "語の", "文"], "wide characters take two columns");
    }

    #[test]
    fn a_styled_line_wraps_by_words_and_keeps_each_style() {
        use ratatui::style::Stylize;
        let line = Line::from(vec!["the ".into(), "quick brown".bold(), " fox".into()]);
        let rows = wrap_line(line, 9);
        let shown: Vec<Vec<(String, bool)>> = rows
            .iter()
            .map(|row| row.spans.iter().map(|s| (s.content.to_string(), s.style == Style::new().bold())).collect())
            .collect();
        assert_eq!(
            shown,
            [
                vec![("the ".into(), false), ("quick".into(), true)],
                vec![("brown".into(), true), (" fox".into(), false)]
            ]
        );
    }
}
