use std::io::Write;

use app::EngineEvent;

const SHOWN: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Chat,
    Log,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Nothing,
    Text,
    Thinking,
}

pub struct Trace<W: Write> {
    out: W,
    style: Style,
    color: bool,
    open: Open,
    pending: String,
    label: String,
}

pub fn short(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(SHOWN) {
        Some((at, _)) => format!("{}…", &flat[..at]),
        None => flat,
    }
}

pub fn clock() -> String {
    jiff::Zoned::now().strftime("%H:%M:%S").to_string()
}

impl<W: Write> Trace<W> {
    pub fn new(out: W, style: Style, color: bool) -> Self {
        Self { out, style, color, open: Open::Nothing, pending: String::new(), label: String::new() }
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.color { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_owned() }
    }

    fn put(&mut self, text: &str) {
        let _ = self.out.write_all(text.as_bytes());
        let _ = self.out.flush();
    }

    pub fn close(&mut self) {
        match (self.style, self.open) {
            (_, Open::Nothing) => {}
            (Style::Chat, _) => self.put("\n"),
            (Style::Log, open) => {
                let rest = std::mem::take(&mut self.pending);
                if !rest.trim().is_empty() {
                    let label = self.label.clone();
                    self.logged(open, &label, rest.trim_end());
                }
            }
        }
        self.open = Open::Nothing;
    }

    fn logged(&mut self, open: Open, label: &str, line: &str) {
        let tag = if open == Open::Thinking { self.paint("2", "think") } else { self.paint("1", "text") };
        let line = if open == Open::Thinking { self.paint("2", line) } else { line.to_owned() };
        let at = self.paint("2", &clock());
        self.put(&format!("{at} {label}{tag} {line}\n"));
    }

    pub fn line(&mut self, label: &str, text: &str) {
        self.close();
        let text = match self.style {
            Style::Chat => text.to_owned(),
            Style::Log => format!("{} {label}{text}", self.paint("2", &clock())),
        };
        self.put(&format!("{text}\n"));
    }

    fn stream(&mut self, label: &str, open: Open, piece: &str) {
        if self.open != open {
            self.close();
            self.open = open;
            label.clone_into(&mut self.label);
            if self.style == Style::Chat && open == Open::Thinking {
                let started = self.paint("2", "· ");
                self.put(&started);
            }
        }
        match self.style {
            Style::Chat => {
                let shown = if open == Open::Thinking { self.paint("2", piece) } else { piece.to_owned() };
                self.put(&shown);
            }
            Style::Log => {
                self.pending.push_str(piece);
                while let Some(at) = self.pending.find('\n') {
                    let line: String = self.pending.drain(..=at).collect();
                    if !line.trim().is_empty() {
                        self.logged(open, label, line.trim_end());
                    }
                }
            }
        }
    }

    pub fn event(&mut self, label: &str, event: &EngineEvent) {
        match event {
            EngineEvent::TextDelta(piece) => self.stream(label, Open::Text, piece),
            EngineEvent::ThinkingDelta(piece) => self.stream(label, Open::Thinking, piece),
            EngineEvent::AgentEvent { index, event } => self.nested(label, *index, event),
            other => {
                if let Some(text) = self.described(other) {
                    self.line(label, &text);
                }
            }
        }
    }

    fn nested(&mut self, label: &str, index: usize, event: &EngineEvent) {
        if matches!(event, EngineEvent::TextDelta(_) | EngineEvent::ThinkingDelta(_)) {
            return;
        }
        if let Some(text) = self.described(event) {
            self.line(label, &format!("  [{index}] {text}"));
        }
    }

    fn described(&self, event: &EngineEvent) -> Option<String> {
        let said = match event {
            EngineEvent::SessionStarted(session) => self.paint("2", &format!("session {}", session.0)),
            EngineEvent::ToolStarted(call) => {
                format!("{} {}", self.paint("36", &format!("⏺ {}", call.name)), short(&call.summary))
            }
            EngineEvent::ToolProgress { line, .. } | EngineEvent::ToolLog { text: line, .. } => {
                self.paint("2", &format!("  │ {}", short(line)))
            }
            EngineEvent::ToolResult { output, failed, .. } => {
                let mark = if *failed { self.paint("31", "  ⎿ failed") } else { self.paint("32", "  ⎿") };
                format!("{mark} {}", short(output))
            }
            EngineEvent::AgentSpawned { index, kind, summary, .. } => format!("↳ [{index}] {kind}: {}", short(summary)),
            EngineEvent::AgentUpdate { status: domain::AgentStatus::Running { .. }, .. } => return None,
            EngineEvent::AgentUpdate { index, status, summary } => {
                let state = match status {
                    domain::AgentStatus::Done { seconds } => format!("done in {seconds}s"),
                    other => format!("{other:?}").to_lowercase(),
                };
                format!(
                    "↳ [{index}] {state}{}",
                    summary.as_deref().map(|text| format!(": {}", short(text))).unwrap_or_default()
                )
            }
            EngineEvent::AccountSwitched { from, to, model } => {
                format!("⇄ {from} → {to}{}", model.as_deref().map(|model| format!(" ({model})")).unwrap_or_default())
            }
            EngineEvent::FellBack(text) | EngineEvent::Notice(text) | EngineEvent::Steered(text) => {
                self.paint("33", &format!("! {text}"))
            }
            EngineEvent::Refused { tool, reason } => self.paint("33", &format!("⊘ {tool}: {reason}")),
            EngineEvent::Compacted(_) => self.paint("2", "context compacted"),
            EngineEvent::Diagnosed(problem) => self.paint("33", &format!("! {problem:?}")),
            EngineEvent::Completed { duration_ms, cost_usd } => {
                let cost = cost_usd.map(|cost| format!(", ${cost:.4}")).unwrap_or_default();
                self.paint("2", &format!("✓ {:.1}s{cost}", *duration_ms as f64 / 1000.0))
            }
            EngineEvent::Failed(error) => self.paint("31", &format!("✗ {error}")),
            EngineEvent::Failure(kind) => self.paint("31", &format!("✗ {kind:?}")),
            EngineEvent::Cancelled => self.paint("33", "✗ cancelled"),
            _ => return None,
        };
        Some(said)
    }
}

#[cfg(test)]
mod tests {
    use app::SessionId;
    use domain::ToolCall;

    use super::*;

    fn shown(style: Style, events: &[EngineEvent]) -> String {
        let mut out = Vec::new();
        let mut trace = Trace::new(&mut out, style, false);
        for event in events {
            trace.event("[plan] ", event);
        }
        trace.close();
        String::from_utf8(out).expect("utf8")
    }

    #[test]
    fn the_chat_streams_thinking_text_and_tools_as_they_come() {
        let events = [
            EngineEvent::ThinkingDelta("pensando".into()),
            EngineEvent::TextDelta("Olá".into()),
            EngineEvent::TextDelta(" mundo".into()),
            EngineEvent::ToolStarted(ToolCall::new("t1", "Bash", "ls")),
            EngineEvent::ToolResult { id: "t1".into(), output: "a\nb".into(), failed: false },
        ];
        assert_eq!(shown(Style::Chat, &events), "· pensando\nOlá mundo\n⏺ Bash ls\n  ⎿ a b\n");
    }

    #[test]
    fn the_log_gives_one_labelled_line_per_finished_line_of_text() {
        let events = [
            EngineEvent::SessionStarted(SessionId("s1".into())),
            EngineEvent::TextDelta("um\ndo".into()),
            EngineEvent::TextDelta("is".into()),
            EngineEvent::Failed("caiu".into()),
        ];
        let lines: Vec<String> = shown(Style::Log, &events)
            .lines()
            .map(|line| line.split_once(' ').map(|(_, rest)| rest.to_owned()).unwrap_or_default())
            .collect();
        assert_eq!(lines, ["[plan] session s1", "[plan] text um", "[plan] text dois", "[plan] ✗ caiu"]);
    }

    #[test]
    fn a_long_output_is_cut_to_one_short_line() {
        let long = "x ".repeat(400);
        assert!(short(&long).ends_with('…'));
        assert!(short(&long).chars().count() <= SHOWN + 1);
    }
}
