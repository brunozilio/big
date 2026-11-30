use std::time::Instant;

use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};

use super::diffs;
use super::markdown;
use super::stopwatch::Stopwatch;
use super::wrap::{clip, plain, wrap};
use domain::conversation::{Entry, ToolState, Transcript, call};

const SPINNER: [&str; 6] = ["·", "✢", "✳", "✶", "✻", "✽"];
const THINKING_LINES: usize = 3;
const AGENT_STEPS: usize = 3;
const OUTPUT_LINES: usize = 3;

type Lines = Vec<Line<'static>>;

fn dim() -> Style {
    Style::new().fg(Color::DarkGray)
}

pub fn lines(entry: &Entry, width: usize, expanded: bool, out: &mut Lines) {
    match entry {
        Entry::User(text) => user(text, width, out),
        Entry::Thinking { text, done } => thinking(text, *done, width, expanded, out),
        Entry::Assistant(text) => assistant(text, width, out),
        Entry::Tool { name, summary, state, output, input, .. } => {
            tool(&called(name, summary, input.as_ref()), state, out, width);
            if expanded {
                arguments(input.as_ref(), width, out);
            }
            result(output.as_deref(), width, expanded, out);
        }
        Entry::Agent { kind, summary, done, steps, .. } => agent(kind, summary, *done, steps, width, expanded, out),
        Entry::Plan { plan, outcome } => super::plan::lines(plan, *outcome, width, out),
        Entry::Refused { tool, reason } => warned(&format!("⊘ {tool}: {reason}"), width, out),
        Entry::Repeated { tool } => warned(&format!("↻ {tool} was called again with the same arguments"), width, out),
        Entry::Sent { from, text } => user(&format!("{from}: {text}"), width, out),
        Entry::Attached { names } => said(&format!("Attached {}", names.join(", ")), width, dim(), out),
        Entry::Recap(text) => said(text, width, dim(), out),
        Entry::Held { source, text } => said(&format!("[{source}] {text}"), width, dim(), out),
        Entry::Diff { .. }
        | Entry::Scheduled { .. }
        | Entry::Rewound { .. }
        | Entry::Branched
        | Entry::Lesson { .. } => {}
        Entry::Notice(text) | Entry::Passing(text) => said(text, width, dim(), out),
        Entry::Finished { duration_ms, cost_usd } => {
            said(&domain::conversation::done(*duration_ms, *cost_usd), width, dim(), out);
        }
        Entry::Interrupted => said(domain::conversation::INTERRUPTED, width, dim(), out),
        Entry::Compacted { freed } => said(&domain::conversation::compacted(*freed), width, dim(), out),
        Entry::Error(text) => error(text, width, out),
    }
}

fn user(text: &str, width: usize, out: &mut Lines) {
    out.push(Line::from(""));
    for (i, line) in wrap(&plain(text), width.saturating_sub(2)).into_iter().enumerate() {
        out.push(Line::from(vec![if i == 0 { "> " } else { "  " }.fg(Color::Magenta), line.bold()]));
    }
}

fn thinking(text: &str, done: bool, width: usize, expanded: bool, out: &mut Lines) {
    let italic = dim().add_modifier(Modifier::ITALIC);
    out.push(Line::from(""));
    out.push(Line::styled(if done { "✻ Thought" } else { "✻ Thinking…" }, italic));
    if done && !expanded {
        return;
    }
    let wrapped = wrap(plain(text).trim(), width.saturating_sub(2));
    let skip = if expanded { 0 } else { wrapped.len().saturating_sub(THINKING_LINES) };
    for line in wrapped.into_iter().skip(skip) {
        out.push(Line::styled(format!("  {line}"), italic));
    }
}

fn assistant(text: &str, width: usize, out: &mut Lines) {
    out.push(Line::from(""));
    for (i, line) in markdown::render(plain(text).trim(), width.saturating_sub(2)).into_iter().enumerate() {
        let mut spans = vec![Span::raw(if i == 0 { "● " } else { "  " })];
        let style = line.style;
        spans.extend(line.spans.into_iter().map(|span| Span::styled(span.content, style.patch(span.style))));
        out.push(Line::from(spans));
    }
}

fn called(name: &str, summary: &str, input: Option<&serde_json::Value>) -> String {
    let given = input.and_then(serde_json::Value::as_object).filter(|fields| summary.is_empty() && !fields.is_empty());
    let Some(fields) = given else { return call(name, summary) };
    let fields: Vec<String> = fields.iter().map(|(key, value)| format!("{key}: {}", argument(value))).collect();
    call(name, &fields.join(", "))
}

fn argument(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn arguments(input: Option<&serde_json::Value>, width: usize, out: &mut Lines) {
    let Some(fields) = input.and_then(serde_json::Value::as_object) else { return };
    for (key, value) in fields {
        let text = plain(&argument(value));
        let room = width.saturating_sub(6 + key.chars().count()).max(10);
        for (at, line) in text.lines().flat_map(|line| wrap(line, room)).enumerate() {
            let label = if at == 0 { format!("{key}: ") } else { " ".repeat(key.chars().count() + 2) };
            out.push(Line::from(vec![
                Span::styled(format!("    {label}"), dim().fg(Color::Cyan)),
                Span::styled(line, dim()),
            ]));
        }
    }
}

fn tool(called: &str, state: &ToolState, out: &mut Lines, width: usize) {
    let (mark, color) = match state {
        ToolState::Running => ("○ ", Color::Cyan),
        ToolState::Done => ("● ", Color::Green),
        ToolState::Failed => ("● ", Color::Red),
    };
    out.push(Line::from(""));
    let first = clip(plain(called).lines().next().unwrap_or_default(), width.saturating_sub(2));
    out.push(Line::from(vec![mark.fg(color), first.bold()]));
}

fn result(output: Option<&str>, width: usize, expanded: bool, out: &mut Lines) {
    match output.map(str::trim_end).filter(|output| !output.trim().is_empty()) {
        Some(output) if diffs::is_edit(output) => diffs::edit(output, width, expanded, out),
        Some(output) => tool_output(&plain(output.trim()), width, expanded, out),
        None => {}
    }
}

fn tool_output(output: &str, width: usize, expanded: bool, out: &mut Lines) {
    let (note, output) = match output.split_once('\n') {
        Some((first, rest)) if first.starts_with(domain::output::CUT_NOTE) => (Some(first), rest),
        _ => (None, output),
    };
    let noted: Vec<String> = note.map(|note| wrap(note, width.saturating_sub(4))).unwrap_or_default();
    for (i, line) in noted.iter().enumerate() {
        out.push(under(i, line, width));
    }
    let shown: Vec<&str> = output.lines().take(if expanded { usize::MAX } else { OUTPUT_LINES }).collect();
    let more = output.lines().count().saturating_sub(shown.len());
    let wrapped = shown.iter().flat_map(|line| match expanded {
        true => wrap(line, width.saturating_sub(4)),
        false => vec![(*line).to_owned()],
    });
    for (i, line) in wrapped.enumerate() {
        out.push(under(noted.len() + i, &line, width));
    }
    if more > 0 {
        out.push(Line::styled(format!("    … +{more} lines ({})", diffs::EXPAND), dim()));
    }
}

fn under(row: usize, text: &str, width: usize) -> Line<'static> {
    let text = wrap(text, width.saturating_sub(4)).into_iter().next().unwrap_or_default();
    Line::styled(format!("{}{text}", if row == 0 { "  ⎿ " } else { "    " }), dim())
}

fn agent(
    kind: &str,
    summary: &str,
    done: Option<bool>,
    steps: &[String],
    width: usize,
    expanded: bool,
    out: &mut Lines,
) {
    let color = match done {
        None => Color::Yellow,
        Some(true) => Color::Green,
        Some(false) => Color::Red,
    };
    out.push(Line::from(""));
    out.push(Line::from(vec!["● ".fg(color), kind.to_owned().bold(), format!("({summary})").into()]));
    let skip = if expanded { 0 } else { steps.len().saturating_sub(AGENT_STEPS) };
    for (i, step) in steps.iter().skip(skip).enumerate() {
        out.push(under(i, step, width));
    }
    match done {
        Some(_) if !steps.is_empty() => {
            out.push(Line::styled(format!("    Done ({} tool uses)", steps.len()), dim()));
        }
        None if skip > 0 => out.push(Line::styled(format!("    +{skip} more tool uses"), dim())),
        _ => {}
    }
}

fn warned(text: &str, width: usize, out: &mut Lines) {
    said(text, width, Style::new().fg(Color::Yellow), out);
}

fn error(text: &str, width: usize, out: &mut Lines) {
    out.push(Line::from(""));
    for (i, line) in wrap(text, width.saturating_sub(2)).into_iter().enumerate() {
        let mut spans = vec![if i == 0 { "✗ ".fg(Color::Red).bold() } else { "  ".into() }];
        match line.split_once(": ").filter(|(label, _)| i == 0 && label.len() <= 48) {
            Some((label, detail)) => {
                spans.extend([format!("{label}:").fg(Color::Red).bold(), format!(" {detail}").into()]);
            }
            None => spans.push(line.into()),
        }
        out.push(Line::from(spans));
    }
}

fn said(text: &str, width: usize, dim: Style, out: &mut Lines) {
    out.push(Line::from(""));
    out.extend(wrap(&plain(text), width).into_iter().map(|line| notice(line, dim)));
}

fn notice(line: String, dim: Style) -> Line<'static> {
    if let Some(rest) = line.strip_prefix("✓ ") {
        return Line::from(vec!["✓ ".green(), Span::styled(rest.to_owned(), dim)]);
    }
    match line.split_once(' ') {
        Some((command, rest)) if command.len() > 1 && command.starts_with('/') && !command[1..].contains('/') => {
            Line::from(vec![command.to_owned().cyan(), Span::styled(format!(" {rest}"), dim)])
        }
        _ => Line::styled(line, dim),
    }
}

pub fn working(started: Stopwatch, transcript: &Transcript, width: usize) -> Line<'static> {
    let elapsed = started.elapsed(Instant::now());
    let tick = usize::try_from(elapsed.as_millis() / 120).unwrap_or(0);
    let shown_above = matches!(
        transcript.entries.last(),
        Some(Entry::Tool { name, summary, state: ToolState::Running, .. })
            if transcript.activity.as_deref() == Some(call(name, summary).as_str())
    );
    let doing = transcript.activity.clone().filter(|_| !shown_above).unwrap_or_else(|| "Working".into());
    let doing = wrap(&doing, width.saturating_sub(40).max(10)).into_iter().next().unwrap_or_default();
    let mut detail = format!("{}s", elapsed.as_secs());
    if transcript.written > 0 {
        detail.push_str(&format!(" · ↓ {} tokens", tokens(transcript.written)));
    }
    Line::from(vec![
        Span::raw(format!("{} ", SPINNER[tick % SPINNER.len()])).fg(Color::Magenta),
        Span::raw(format!("{doing}…")).fg(Color::Magenta),
        format!(" ({detail} · esc to interrupt)").dim(),
    ])
}

pub fn tokens(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..10_000 => format!("{:.1}k", count as f64 / 1_000.0),
        _ => format!("{}k", count / 1_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_counts_read_short() {
        assert_eq!([tokens(950), tokens(1_234), tokens(34_567)], ["950", "1.2k", "34k"]);
    }

    #[test]
    fn a_notice_that_opens_with_a_command_shows_the_command_apart() {
        let dim = Style::new().fg(Color::DarkGray);
        let line = notice("/retry sends it again".into(), dim);
        assert_eq!(line.spans[0].content, "/retry");
        assert_eq!(line.spans[0].style.fg, Some(Color::Cyan));
        assert_eq!(notice("/usr/bin is a path".into(), dim).spans.len(), 1, "a path is not a command");
        assert_eq!(notice("plain words".into(), dim).spans.len(), 1);
    }
}
