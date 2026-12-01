use domain::conversation::Entry;
use domain::workflow::WorkItem;
use serde_json::{Value, json};

use crate::session_view::Shown;
use crate::state::Shared;

const PREVIEW: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub at: i64,
    pub by_agent: bool,
    pub text: String,
}

pub fn asked_of(item: &WorkItem) -> &str {
    let text = item.input["description"].as_str().filter(|text| !text.trim().is_empty());
    text.or_else(|| item.input["title"].as_str()).unwrap_or_default().trim()
}

fn brief(text: &str) -> String {
    text.trim().chars().take(PREVIEW).collect()
}

pub fn last(shown: &Shown, asked: &str) -> Option<Said> {
    let entries = shown.transcript.entries.iter().zip(&shown.times).rev();
    let mut spoken = entries.filter_map(|(entry, at)| {
        let (by_agent, text) = match entry {
            Entry::User(text) => (false, text),
            Entry::Sent { text, .. } => (text.trim() != asked, text),
            Entry::Assistant(text) => (true, text),
            _ => return None,
        };
        (!text.trim().is_empty()).then(|| Said { at: *at, by_agent, text: brief(text) })
    });
    spoken.next()
}

fn begun_by_person(shared: &Shared, item: &WorkItem, session: &str) -> bool {
    let orchestrator = &shared.backend.orchestrator;
    let within = json!({ "application": item.input["application"] });
    let sourced = item.input["sources"].as_array().is_some_and(|sources| !sources.is_empty());
    !sourced
        && item.input["conversation"].is_null()
        && orchestrator::talk_sessions(item).iter().any(|found| found == session)
        && orchestrator.aside(&item.workflow, &within)
}

pub fn spoken_for(events: &mut [Value], asked: &str) {
    let Some(first) = events.iter_mut().find(|event| event["type"] == "user") else { return };
    if first["author"]["agent"] == true && first["text"].as_str().map(str::trim) == Some(asked) {
        first["author"] = crate::session_view::you();
        if let Some(fields) = first.as_object_mut() {
            fields.remove("agent");
        }
    }
}

pub fn by_person(shared: &Shared, session: &str, events: &mut [Value]) {
    if !events.iter().any(|event| event["type"] == "user" && event["author"]["agent"] == true) {
        return;
    }
    let items = shared.backend.store.active_items().unwrap_or_default();
    if let Some(item) = items.iter().find(|item| begun_by_person(shared, item, session)) {
        spoken_for(events, asked_of(item));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(entries: Vec<Entry>) -> Shown {
        let mut shown = Shown::default();
        for (entry, at) in entries.into_iter().zip(1..) {
            shown.transcript.entries.push(entry);
            shown.stamp(at);
        }
        shown
    }

    #[test]
    fn the_last_line_is_what_was_said_last_and_by_whom() {
        let sent = |text: &str| Entry::Sent { from: "aside".into(), text: text.into() };
        let said = |at, by_agent, text: &str| Some(Said { at, by_agent, text: text.into() });
        assert_eq!(last(&shown(vec![sent("Oi")]), "Oi"), said(1, false, "Oi"));
        assert_eq!(last(&shown(vec![sent("Oi"), Entry::Assistant("Olá".into())]), "Oi"), said(2, true, "Olá"));
        let quiet = vec![Entry::User("E agora?".into()), Entry::Notice("Limite".into()), Entry::Assistant(" ".into())];
        assert_eq!(last(&shown(quiet), "Oi"), said(1, false, "E agora?"));
        assert_eq!(last(&shown(Vec::new()), "Oi"), None);
    }

    #[test]
    fn what_the_person_asked_is_theirs_and_what_a_step_wrote_is_not() {
        let event = || json!({ "type": "user", "text": "Oi", "agent": "aside", "author": { "id": "agent:aside", "agent": true } });
        let mut asked = [event()];
        spoken_for(&mut asked, "Oi");
        assert_eq!((&asked[0]["author"]["you"], &asked[0]["agent"]), (&json!(true), &Value::Null));
        let mut other = [event()];
        spoken_for(&mut other, "Outra coisa");
        assert_eq!(other[0], event());
    }
}
