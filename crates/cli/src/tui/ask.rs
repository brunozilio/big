use app::{AgentAsk, AskKind, Decision, PermissionMode};
use domain::Question;
use domain::permission::{Consent, Offer, Scope};

const DAY: u64 = 24 * 60 * 60;
const SOMETHING_ELSE: &str = "Something else: type your answer";

#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub ask: AgentAsk,
    pub question: usize,
    pub cursor: usize,
    pub picked: Vec<Vec<usize>>,
    pub typed: Vec<Option<String>>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Char(char),
    Up,
    Down,
    Enter,
    Esc,
    Backspace,
}

#[derive(Debug, Clone, PartialEq)]
enum Pick {
    Decide(Decision),
    Option(usize),
    Note,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub label: String,
    pub about: String,
    pub key: Option<char>,
    pick: Pick,
}

impl Choice {
    fn new(label: impl Into<String>, key: Option<char>, pick: Pick) -> Self {
        Self { label: label.into(), about: String::new(), key, pick }
    }

    fn deciding(label: impl Into<String>, key: Option<char>, decision: Decision) -> Self {
        Self::new(label, key, Pick::Decide(decision))
    }
}

fn lasting(scope: Scope, offer: &Offer) -> String {
    match (scope, offer.ttl.map(|seconds| seconds / DAY)) {
        (Scope::Always, Some(0)) => "Yes, and don't ask again for a while".to_owned(),
        (Scope::Always, Some(days)) => format!("Yes, and don't ask again for {days} days"),
        (Scope::Always, None) => "Yes, and don't ask again".to_owned(),
        (Scope::Once, _) => "Yes, just this once".to_owned(),
        (scope, _) => format!("Yes, and don't ask again this {}", scope.word()),
    }
}

fn permission(rememberable: bool, offer: &Offer) -> Vec<Choice> {
    let mut choices = vec![Choice::deciding("Yes", Some('y'), Decision::Allow)];
    let widest = offer.widest();
    let mut narrower: Vec<Scope> = offer.scopes.iter().copied().filter(|scope| Some(*scope) != widest).collect();
    narrower.sort_unstable();
    for scope in narrower {
        choices.push(Choice::deciding(lasting(scope, offer), None, Decision::AllowFor(Consent::to(scope))));
    }
    if rememberable {
        let label = widest.map_or_else(|| "Yes, and don't ask again".to_owned(), |scope| lasting(scope, offer));
        choices.push(Choice::deciding(label, Some('a'), Decision::AllowAlways));
    }
    choices.push(Choice::new("No, and tell the agent what to do instead", Some('n'), Pick::Note));
    choices
}

fn plan() -> Vec<Choice> {
    vec![
        Choice::deciding("Yes, and work on its own", None, Decision::Approve(PermissionMode::Auto)),
        Choice::deciding("Yes, and ask before edits and commands", None, Decision::Approve(PermissionMode::Ask)),
        Choice::deciding("Yes, but don't carry it out here", None, Decision::Approve(PermissionMode::Plan)),
        Choice::new("No, keep planning and say what to change", None, Pick::Note),
    ]
}

fn options(question: &Question) -> Vec<Choice> {
    let mut choices: Vec<Choice> = question
        .options
        .iter()
        .enumerate()
        .map(|(at, option)| Choice {
            about: option.description.clone(),
            ..Choice::new(option.label.clone(), None, Pick::Option(at))
        })
        .collect();
    choices.push(Choice::new(SOMETHING_ELSE, None, Pick::Note));
    choices
}

impl Pending {
    pub fn new(ask: AgentAsk) -> Self {
        Self { ask, question: 0, cursor: 0, picked: Vec::new(), typed: Vec::new(), note: None }
    }

    pub fn questions(&self) -> &[Question] {
        match &self.ask.kind {
            AskKind::Questions(questions) => questions,
            AskKind::Permission { .. } | AskKind::Plan { .. } => &[],
        }
    }

    pub fn choices(&self) -> Vec<Choice> {
        match &self.ask.kind {
            AskKind::Permission { rememberable, consent, .. } => permission(*rememberable, consent),
            AskKind::Questions(questions) => questions.get(self.question).map(options).unwrap_or_default(),
            AskKind::Plan { .. } => plan(),
        }
    }

    pub fn multi(&self) -> bool {
        self.questions().get(self.question).is_some_and(|question| question.multi)
    }

    pub fn marked(&self, choice: usize) -> bool {
        self.picked.get(self.question).is_some_and(|picked| picked.contains(&choice))
    }

    pub fn write(&mut self, text: &str) {
        if let Some(note) = &mut self.note {
            note.push_str(text);
        }
    }

    pub fn key(&mut self, key: Key) -> Option<Decision> {
        if self.note.is_some() {
            return self.noting(key);
        }
        let choices = self.choices();
        match key {
            Key::Esc => return Some(Decision::Deny),
            Key::Backspace => {}
            Key::Up => self.cursor = super::commands::step(self.cursor, choices.len(), false),
            Key::Down => self.cursor = super::commands::step(self.cursor, choices.len(), true),
            Key::Enter => return self.pick(&choices, self.cursor),
            Key::Char(' ') if self.multi() => self.toggle_at(&choices, self.cursor),
            Key::Char('n') if matches!(self.ask.kind, AskKind::Permission { .. }) => return Some(Decision::Deny),
            Key::Char(typed) => {
                if let Some(at) = choices.iter().position(|choice| choice.key == Some(typed)) {
                    return self.pick(&choices, at);
                }
                return self.numbered(&choices, typed);
            }
        }
        None
    }

    fn noting(&mut self, key: Key) -> Option<Decision> {
        let note = self.note.as_mut()?;
        match key {
            Key::Char(c) => note.push(c),
            Key::Backspace => {
                note.pop();
            }
            Key::Up | Key::Down => {}
            Key::Esc if !self.questions().is_empty() => self.note = None,
            Key::Esc => return Some(Decision::Deny),
            Key::Enter => return self.noted(),
        }
        None
    }

    fn noted(&mut self) -> Option<Decision> {
        let said = self.note.take().unwrap_or_default().trim().to_owned();
        if self.questions().is_empty() {
            return Some(if said.is_empty() { Decision::Deny } else { Decision::DenyWith(said) });
        }
        if said.is_empty() {
            return None;
        }
        self.typed.resize(self.question + 1, None);
        self.typed[self.question] = Some(said);
        self.next_question()
    }

    fn numbered(&mut self, choices: &[Choice], typed: char) -> Option<Decision> {
        let number = typed.to_digit(10).and_then(|digit| usize::try_from(digit).ok())?;
        let at = number.checked_sub(1).filter(|at| *at < choices.len())?;
        self.cursor = at;
        if self.multi() && matches!(choices[at].pick, Pick::Option(_)) {
            self.toggle_at(choices, at);
            return None;
        }
        self.pick(choices, at)
    }

    fn toggle_at(&mut self, choices: &[Choice], at: usize) {
        let Some(Pick::Option(option)) = choices.get(at).map(|choice| &choice.pick) else { return };
        let option = *option;
        let picked = self.answers();
        match picked.iter().position(|known| *known == option) {
            Some(known) => {
                picked.remove(known);
            }
            None => picked.push(option),
        }
    }

    fn answers(&mut self) -> &mut Vec<usize> {
        if self.picked.len() <= self.question {
            self.picked.resize(self.question + 1, Vec::new());
        }
        &mut self.picked[self.question]
    }

    fn pick(&mut self, choices: &[Choice], at: usize) -> Option<Decision> {
        match choices.get(at).map(|choice| choice.pick.clone()) {
            None => Some(Decision::Deny),
            Some(Pick::Decide(decision)) => Some(decision),
            Some(Pick::Note) => {
                self.note = Some(String::new());
                None
            }
            Some(Pick::Option(option)) => {
                let multi = self.multi();
                let picked = self.answers();
                if !multi {
                    *picked = vec![option];
                } else if picked.is_empty() {
                    picked.push(option);
                }
                self.next_question()
            }
        }
    }

    fn next_question(&mut self) -> Option<Decision> {
        self.question += 1;
        self.cursor = 0;
        if self.question < self.questions().len() {
            return None;
        }
        let count = self.questions().len();
        self.picked.resize(count, Vec::new());
        self.picked.iter_mut().for_each(|picked| picked.sort_unstable());
        if self.typed.iter().any(Option::is_some) {
            return Some(Decision::DenyWith(self.in_words()));
        }
        Some(Decision::Answer(std::mem::take(&mut self.picked)))
    }

    fn in_words(&self) -> String {
        let said = |at: usize, question: &Question| match self.typed.get(at).cloned().flatten() {
            Some(typed) => typed,
            None => {
                let labels = self.picked[at].iter().filter_map(|option| question.options.get(*option));
                labels.map(|option| option.label.as_str()).collect::<Vec<_>>().join(", ")
            }
        };
        match self.questions() {
            [only] => said(0, only),
            many => {
                let lines =
                    many.iter().enumerate().map(|(at, question)| format!("{} {}", question.text, said(at, question)));
                lines.collect::<Vec<_>>().join("\n")
            }
        }
    }
}

#[cfg(test)]
#[path = "ask_tests.rs"]
mod tests;
