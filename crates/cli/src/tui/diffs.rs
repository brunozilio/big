use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use super::wrap::wrap;

const FOLDED: usize = 20;
pub const EXPAND: &str = "ctrl+o to expand";

pub fn is_edit(output: &str) -> bool {
    output.lines().nth(1).is_some_and(|line| {
        let rest = line.trim_start();
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        digits > 0 && matches!(rest[digits..].get(..2), Some(" +" | " -" | "  "))
    })
}

pub fn edit(output: &str, width: usize, expanded: bool, out: &mut Vec<Line<'static>>) {
    let mut lines = output.lines();
    let heading = lines.next();
    if let Some(heading) = heading {
        out.push(Line::styled(format!("  ⎿ {heading}"), dim()));
    }
    let ext = heading.and_then(super::highlight::extension);
    let body: Vec<&str> = lines.collect();
    for line in body.iter().take(if expanded { usize::MAX } else { FOLDED }) {
        let rest = line.trim_start();
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let mark = rest[digits..].chars().nth(1).unwrap_or(' ');
        out.push(row(&rest[..digits], mark, rest.get(digits + 3..).unwrap_or(""), width, ext));
    }
    more(body.len(), expanded, out);
}

fn colour(mark: char) -> Style {
    let theme = super::theme::current();
    match mark {
        '+' => Style::new().bg(theme.added_bg()),
        '-' => Style::new().bg(theme.removed_bg()),
        _ => Style::new(),
    }
}

fn sign(mark: char) -> Style {
    let theme = super::theme::current();
    match mark {
        '+' => colour(mark).fg(theme.added_mark()),
        '-' => colour(mark).fg(theme.removed_mark()),
        _ => Style::new(),
    }
}

fn row(number: &str, mark: char, text: &str, width: usize, ext: Option<&str>) -> Line<'static> {
    let text = wrap(&super::wrap::plain(text), width.saturating_sub(12)).into_iter().next().unwrap_or_default();
    let filled = fill(&text, width);
    let mut spans =
        vec![Span::styled(format!("    {number:>5} "), dim()), Span::styled(format!("{mark} "), sign(mark))];
    if mark == ' ' || super::theme::current().banded() {
        spans.extend(super::highlight::spans(ext, &text, colour(mark)));
    } else {
        spans.push(Span::styled(text.clone(), sign(mark)));
    }
    spans.push(Span::styled(filled[text.len()..].to_owned(), colour(mark)));
    Line::from(spans)
}

fn fill(text: &str, width: usize) -> String {
    let pad = width.saturating_sub(12 + unicode_width::UnicodeWidthStr::width(text));
    format!("{text}{}", " ".repeat(pad))
}

fn more(total: usize, expanded: bool, out: &mut Vec<Line<'static>>) {
    if !expanded && total > FOLDED {
        out.push(Line::styled(format!("          … +{} lines ({EXPAND})", total - FOLDED), dim()));
    }
}

fn dim() -> Style {
    Style::new().fg(Color::DarkGray)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>().trim_end().to_owned())
            .collect()
    }

    #[test]
    fn an_edit_shows_numbered_lines_on_their_colours() {
        let output = "Edited f.rs · Added 1 lines, removed 1\n    3 -     let x = 1;\n    3 +     let x = 2;";
        assert!(is_edit(output));
        assert!(!is_edit("Read 3 lines\nfn main() {}"));
        let mut lines = Vec::new();
        edit(output, 60, false, &mut lines);
        assert_eq!(
            text(&lines),
            ["  ⎿ Edited f.rs · Added 1 lines, removed 1", "        3 -     let x = 1;", "        3 +     let x = 2;"]
        );
        let theme = super::super::theme::current();
        assert_eq!(lines[1].spans[1].style.bg, Some(theme.removed_bg()));
        assert_eq!(lines[2].spans[1].style.bg, Some(theme.added_bg()));
        assert_eq!(lines[2].spans[1].style.fg, Some(theme.added_mark()));
    }

    #[test]
    fn a_long_change_folds_until_expanded() {
        let output = format!(
            "Created a · Wrote 30 lines\n{}",
            (1..=30).map(|n| format!("{n:>5} + x")).collect::<Vec<_>>().join("\n")
        );
        let (mut folded, mut expanded) = (Vec::new(), Vec::new());
        edit(&output, 60, false, &mut folded);
        edit(&output, 60, true, &mut expanded);
        assert_eq!(folded.len(), 1 + FOLDED + 1);
        assert!(text(&folded).last().is_some_and(|l| l.contains("+10 lines (ctrl+o to expand)")));
        assert_eq!(expanded.len(), 31);
    }
}
