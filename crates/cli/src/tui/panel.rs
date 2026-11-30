use app::AskKind;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::app::App;
use super::ask::{Choice, Pending};
use super::picker::Picker;
use super::wrap::{clip, plain, wrap};

pub fn panel(app: &App, width: u16) -> Vec<Line<'static>> {
    let width = usize::from(width).saturating_sub(4).max(10);
    let mut lines = Vec::new();
    if let Some(pending) = &app.ask {
        asking(pending, app.asks.len(), width, &mut lines);
    } else if let Some(picker) = &app.overlays.picker {
        picking(picker, app.catalog.loading, width, &mut lines);
    } else if let Some(typed) = app.prompt.input.slash_word() {
        completing(app, typed, width, &mut lines);
    } else if app.ui.show_tasks && !app.transcript.tasks.is_empty() {
        tasks(&app.transcript.tasks, width, &mut lines);
    } else if app.transcript.entries.is_empty() && app.prompt.input.is_empty() && !app.busy() {
        for (key, what) in START {
            lines.push(Line::from(vec![format!(" {key:<10}").cyan(), what.dark_gray()]));
        }
    }
    lines
}

const START: [(&str, &str); 4] = [
    ("/model", "switch the model"),
    ("/mode", "let it act, ask first or only plan (shift+tab)"),
    ("/agent", "talk to another agent"),
    ("/help", "the commands and keys"),
];

fn picking(picker: &Picker, loading: bool, width: usize, lines: &mut Vec<Line<'static>>) {
    let found = picker.found();
    let mut title = vec![picker.title.clone().bold()];
    if !picker.query.is_empty() {
        title.push(format!("  {}▏", picker.query).fg(Color::Magenta));
    }
    lines.push(Line::from(title));
    let window = picker.window();
    for (row, at) in found.iter().enumerate().skip(window.start).take(window.len()) {
        let Some((name, about)) = picker.items.get(*at) else { continue };
        let here = row == picker.cursor;
        let style = if here { Style::new().fg(Color::Cyan) } else { Style::new() };
        let name = clip(&format!("{}{name}", if here { "❯ " } else { "  " }), width);
        let about = clip(about, width.saturating_sub(name.width() + 2));
        lines.push(Line::from(vec![Span::styled(name, style), format!("  {about}").dim()]));
    }
    let hint = match (found.len(), loading) {
        (0, true) => "Loading… · esc closes".to_owned(),
        (0, false) => "Nothing found · backspace widens · esc closes".to_owned(),
        (count, _) if window.len() < count => {
            format!("{} of {count} · ↑↓ more · type to search · Enter picks · esc closes", picker.cursor + 1)
        }
        _ => "↑↓ · type to search · Enter picks · esc closes".to_owned(),
    };
    lines.push(Line::from(clip(&hint, width)).dim());
}

fn completing(app: &App, typed: &str, width: usize, lines: &mut Vec<Line<'static>>) {
    let found = super::commands::suggestions(typed, app.catalog.skills());
    let total = found.len();
    let chosen = app.prompt.suggestion % total.max(1);
    let window = super::commands::shown(total, chosen);
    let more = window.len() < total;
    let shown: Vec<(usize, (String, String))> =
        found.into_iter().enumerate().skip(window.start).take(window.len()).collect();
    let column = shown.iter().map(|(_, (name, _))| name.chars().count()).max().unwrap_or(0).clamp(6, 22) + 3;
    for (i, (name, about)) in shown {
        let picked = i == chosen;
        let style = if picked { Style::new().fg(Color::Cyan).bold() } else { Style::new() };
        let about = clip(&about, width.saturating_sub(column + 2));
        let name = format!("{}/{name}", if picked { "› " } else { "  " });
        let name = format!("{name:<width$}", width = column + 2);
        let used = name.chars().count() + about.chars().count();
        let pad = " ".repeat((width + 2).saturating_sub(used));
        let mut row = Line::from(vec![Span::styled(name, style), about.dark_gray(), pad.into()]);
        if picked {
            row = row.bg(super::theme::current().selection_bg());
        }
        lines.push(row);
    }
    if more {
        lines.push(Line::from(format!("  {} of {total} · ↑↓ more · tab completes", chosen + 1)).dark_gray());
    }
}

fn tasks(tasks: &[domain::events::TaskItem], width: usize, lines: &mut Vec<Line<'static>>) {
    let done = tasks.iter().filter(|task| task.status == "completed").count();
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        " Tasks".bold(),
        format!("  {done} of {} done · ctrl+t hides", tasks.len()).dark_gray(),
    ]));
    for task in tasks {
        let subject = clip(&task.subject, width.saturating_sub(5));
        lines.push(match task.status.as_str() {
            "completed" => Line::from(vec!["   ✓ ".green(), subject.dark_gray().crossed_out()]),
            "in_progress" => Line::from(vec!["   ● ".cyan(), subject.bold()]),
            _ => Line::from(vec!["   ○ ".dark_gray(), subject.into()]),
        });
    }
}

fn asking(pending: &Pending, waiting: usize, width: usize, lines: &mut Vec<Line<'static>>) {
    for line in wrap(&title(pending), width) {
        lines.push(Line::from(line).bold());
    }
    for line in wrap(&disclosed(pending), width).into_iter().filter(|line| !line.is_empty()) {
        lines.push(Line::from(line).fg(Color::Yellow));
    }
    for (i, choice) in pending.choices().into_iter().enumerate() {
        lines.push(offered(pending, i, choice, width));
    }
    if let Some(note) = &pending.note {
        for line in wrap(&format!("> {note}▏"), width) {
            lines.push(Line::from(line).fg(Color::Cyan));
        }
    }
    let more = if waiting > 0 { format!(" · {waiting} more waiting") } else { String::new() };
    lines.push(Line::from(clip(&format!("{}{more}", hint(pending)), width)).dim());
}

fn title(pending: &Pending) -> String {
    match &pending.ask.kind {
        AskKind::Permission { tool, subject, .. } => plain(&format!("Allow {tool}: {subject}?")),
        AskKind::Plan { .. } => "Ready to code? The plan is above. Would you like to proceed?".to_owned(),
        AskKind::Questions(questions) => match (questions.get(pending.question), questions.len()) {
            (Some(question), 1) => question.text.clone(),
            (Some(question), count) => format!("({} of {count}) {}", pending.question + 1, question.text),
            (None, _) => String::new(),
        },
    }
}

fn disclosed(pending: &Pending) -> String {
    let AskKind::Permission { disclosed, .. } = &pending.ask.kind else { return String::new() };
    let mut parts = Vec::new();
    if !disclosed.effects.is_empty() {
        parts.push(disclosed.effects.iter().map(|effect| effect.word()).collect::<Vec<_>>().join(", "));
    }
    if let Some(risk) = disclosed.risk {
        parts.push(format!("{} risk", risk.word()));
    }
    if !disclosed.recipients.is_empty() {
        parts.push(format!("to {}", disclosed.recipients.join(", ")));
    }
    if disclosed.revoked_grant {
        parts.push("an earlier permission no longer counts".to_owned());
    }
    parts.join(" · ")
}

fn offered(pending: &Pending, at: usize, choice: Choice, width: usize) -> Line<'static> {
    let here = at == pending.cursor && pending.note.is_none();
    let check = match (pending.multi(), pending.marked(at)) {
        (true, true) => "[x] ",
        (true, false) => "[ ] ",
        (false, _) => "",
    };
    let label = clip(&format!("{check}{}", choice.label), width.saturating_sub(8));
    let room = width.saturating_sub(label.width() + 8);
    let mut spans = vec![
        if here { "❯ ".fg(Color::Yellow) } else { "  ".into() },
        format!("{}. ", at + 1).dark_gray(),
        Span::styled(label, if here { Style::new().bold() } else { Style::new() }),
    ];
    if let Some(key) = choice.key {
        spans.extend(["  ".into(), format!("({key})").cyan()]);
    }
    if !choice.about.is_empty() && room > 8 {
        spans.push(format!("  {}", clip(&choice.about, room)).dim());
    }
    Line::from(spans)
}

fn hint(pending: &Pending) -> &'static str {
    match &pending.ask.kind {
        AskKind::Questions(_) if pending.note.is_some() => "Type your answer · Enter sends · esc goes back",
        _ if pending.note.is_some() => "Tell the agent what to do instead · Enter sends · esc just says no",
        AskKind::Permission { .. } => "↑↓ select · enter confirms · esc denies",
        AskKind::Questions(_) if pending.multi() => "number or space marks · Enter confirms · esc skips",
        AskKind::Questions(_) => "number or ↑↓ Enter · esc skips",
        AskKind::Plan { .. } => "number or ↑↓ Enter · esc keeps planning",
    }
}
