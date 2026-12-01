use std::collections::HashMap;

use domain::Language;
use domain::principal::Principal;
use domain::workflow::WorkItem;
use orchestrator::ItemSummary;
use serde_json::{Value, json};
use store::ConversationMarks;

use super::said::{Said, asked_of};
use crate::error::{ApiError, ApiResult, Spoken, said};
use crate::marks::iso;
use crate::state::Shared;

struct Section {
    key: &'static str,
    glyph: &'static str,
    label: fn() -> Spoken,
}

const SECTIONS: [Section; 4] = [
    Section { key: "you", glyph: "in_review", label: || said("With you", "Contigo", "Com você") },
    Section { key: "running", glyph: "in_progress", label: || said("In progress", "En curso", "Em andamento") },
    Section { key: "talk", glyph: "todo", label: || said("Conversations", "Conversaciones", "Conversas") },
    Section { key: "delivered", glyph: "done", label: || said("Delivered", "Entregado", "Entregue") },
];

#[derive(Debug, Clone, Default)]
pub struct Standing {
    pub at: i64,
    pub waits: bool,
    pub live: bool,
    pub group: &'static str,
    pub session: Option<String>,
    pub asked: Option<String>,
    pub said: Option<Said>,
    pub within: Option<String>,
    pub agent: Option<Value>,
    pub in_group: Option<String>,
}

#[derive(Debug)]
pub struct Shown {
    you: Value,
    marks: HashMap<String, ConversationMarks>,
    standing: HashMap<String, Standing>,
}

fn talked(shared: &Shared, item: &WorkItem) -> Option<Value> {
    let orchestrator = &shared.backend.orchestrator;
    let session = orchestrator::talk_sessions(item).pop();
    let chosen = item.input["agent"].as_str().map(str::to_owned);
    let name = chosen.or_else(|| orchestrator.session_agents(&session?).ok()?.first().map(|card| card.id.clone()))?;
    orchestrator.talker(&name).map(|found| super::people::agent(&found))
}

fn in_group(shared: &Shared, item: &WorkItem) -> Option<String> {
    let kept = item.input["inGroup"].as_str().map(str::to_owned);
    kept.or_else(|| {
        let id = item.input["application"]["id"].as_str()?;
        shared.backend.store.owner_of(store::ownership::APPLICATION, id).ok()
    })
}

fn standing(shared: &Shared, summary: &ItemSummary, item: Option<&WorkItem>) -> Standing {
    let session = item.and_then(|item| orchestrator::talk_sessions(item).pop());
    let live = summary.live || session.as_deref().is_some_and(|session| shared.chats.running(session));
    let waits = summary.asks > 0 || session.as_deref().is_some_and(|session| shared.chats.pending(session).is_some());
    Standing {
        at: summary.updated_at,
        waits,
        live,
        group: crate::item_view::group(summary.group),
        within: item.and_then(|item| item.input["conversation"].as_str().map(str::to_owned)),
        agent: item.and_then(|item| talked(shared, item)),
        in_group: item.and_then(|item| in_group(shared, item)),
        asked: item.map(|item| asked_of(item).to_owned()),
        said: None,
        session,
    }
}

fn heard(
    shared: &Shared,
    person: &Principal,
    standing: &mut HashMap<String, Standing>,
    items: &HashMap<String, WorkItem>,
) -> ApiResult<()> {
    let rows = shared.backend.client.sessions().map_err(ApiError::failed)?;
    let folders: HashMap<String, std::path::PathBuf> = rows.into_iter().map(|row| (row.session.0, row.cwd)).collect();
    for (id, standing) in standing {
        let Some(item) = items.get(id).filter(|item| item.input["creator"] == person.owner()) else { continue };
        let within = json!({ "application": item.input["application"] });
        let Some(session) = standing.session.as_deref() else { continue };
        let Some(folder) = folders.get(session) else { continue };
        if shared.backend.orchestrator.aside(&item.workflow, &within) {
            standing.said = crate::sessions::last_said(shared, session, folder, asked_of(item));
        }
    }
    Ok(())
}

impl Shown {
    pub fn load(shared: &Shared, person: &Principal) -> ApiResult<Shown> {
        let items: HashMap<String, WorkItem> =
            shared.backend.store.items()?.into_iter().map(|item| (item.id.as_str().to_owned(), item)).collect();
        let summaries = shared.backend.orchestrator.items()?;
        let standing = summaries.iter().map(|summary| {
            let id = summary.id.as_str().to_owned();
            let standing = standing(shared, summary, items.get(&id));
            (id, standing)
        });
        let mut standing: HashMap<String, Standing> = standing.collect();
        heard(shared, person, &mut standing, &items)?;
        Ok(Shown { you: you(person), standing, marks: shared.backend.store.conversation_marks(&person.user)? })
    }

    fn of(&self, item: &Value) -> Standing {
        self.standing.get(item["id"].as_str().unwrap_or_default()).cloned().unwrap_or_default()
    }

    fn section<'a>(&self, item: &'a Value) -> &'a str {
        let group = item["group"].as_str().unwrap_or_default();
        if item["aside"] != true {
            return group;
        }
        let standing = self.of(item);
        let id = super::of_item(item["id"].as_str().unwrap_or_default());
        let opened: Vec<&str> =
            self.opened(&id).into_iter().filter_map(|id| self.standing.get(id)).map(|found| found.group).collect();
        if standing.waits || opened.contains(&"you") {
            "you"
        } else if standing.live || opened.contains(&"running") {
            "running"
        } else {
            "talk"
        }
    }

    pub fn listed(&self, item: &Value) -> bool {
        let within = self.of(item).within;
        let held = within.as_deref().and_then(super::item_of);
        held.is_none_or(|id| !self.standing.contains_key(id.as_str()))
    }

    pub fn sections(&self, items: &[Value], language: Language) -> Vec<Value> {
        let within = |key: &str| -> Vec<String> {
            let of = items.iter().filter(|item| self.section(item) == key);
            of.filter_map(|item| item["id"].as_str()).map(super::of_item).collect()
        };
        let shown = |section: &Section| {
            let label = (section.label)().in_language(language);
            json!({ "key": section.key, "label": label, "glyph": section.glyph, "conversations": within(section.key) })
        };
        SECTIONS.iter().map(shown).collect()
    }

    fn opened(&self, conversation: &str) -> Vec<&str> {
        let within = |standing: &Standing| standing.within.as_deref() == Some(conversation);
        let mut found: Vec<&str> =
            self.standing.iter().filter(|(_, standing)| within(standing)).map(|(id, _)| id.as_str()).collect();
        found.sort_by_key(|id| self.standing.get(*id).map_or(0, |standing| standing.at));
        found
    }

    pub fn conversation(&self, item: &Value) -> Value {
        let item_id = item["id"].as_str().unwrap_or_default();
        let id = super::of_item(item_id);
        let marks = self.marks.get(&id).copied().unwrap_or_default();
        let standing = self.of(item);
        let aside = item["aside"] == true;
        let at = standing.said.as_ref().map_or(standing.at, |said| standing.at.max(said.at));
        let answered = standing.said.as_ref().is_some_and(|said| said.by_agent && said.at > marks.read);
        let unread = answered || (self.section(item) == "you" && at > marks.read);
        let worker = standing.agent.clone().unwrap_or_else(|| worker(item));
        let (task, items) =
            if aside { (Value::Null, json!(self.opened(&id))) } else { (item["id"].clone(), json!([item["id"]])) };
        let last = if aside { self.spoken(&id, item, &standing, &worker) } else { opening(&id, item, &worker) };
        json!({
            "id": id, "inGroup": standing.in_group, "title": item["title"], "origin": item["origin"], "task": task, "items": items,
            "session": if aside { json!(standing.session) } else { Value::Null }, "says": false,
            "members": [member(&self.you), member(&worker)], "last": last, "unread": i64::from(unread),
            "muted": marks.muted, "pinned": marks.pinned, "archived": !item["archivedAt"].is_null(),
            "updatedAt": iso(at),
        })
    }

    fn spoken(&self, id: &str, item: &Value, standing: &Standing, worker: &Value) -> Value {
        let asked = standing.asked.as_deref().map_or_else(|| item["title"].clone(), |asked| json!(asked));
        let (at, author, text) = match &standing.said {
            Some(said) => (json!(iso(said.at)), if said.by_agent { worker } else { &self.you }, json!(said.text)),
            None => (item["createdAt"].clone(), &self.you, asked),
        };
        let name = if standing.said.is_some() { "last" } else { "first" };
        json!({
            "id": format!("{id}-{name}"), "conversation": id, "at": at, "author": author["id"],
            "blocks": [{ "type": "text", "text": text }],
        })
    }
}

fn opening(id: &str, item: &Value, worker: &Value) -> Value {
    json!({
        "id": format!("{id}-first"), "conversation": id, "at": item["createdAt"], "author": worker["id"],
        "blocks": [{ "type": "item", "item": item["id"], "title": item["title"] }],
    })
}

fn member(contact: &Value) -> Value {
    json!({ "contact": contact })
}

fn you(person: &Principal) -> Value {
    let name = if person.name.is_empty() { &person.email } else { &person.name };
    json!({
        "id": person.user.as_str(), "kind": "person", "name": name, "about": null, "avatar": null,
        "agent": false, "you": true,
    })
}

fn worker(item: &Value) -> Value {
    json!({
        "id": item["workflow"], "kind": "workflow", "name": item["workflow"], "about": null, "avatar": null,
        "agent": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, group: &str, aside: bool) -> Value {
        json!({ "id": id, "group": group, "aside": aside, "title": "T", "workflow": "w", "archivedAt": null })
    }

    fn shown(standing: &[(&str, Standing)], read: i64) -> Shown {
        let marks = ConversationMarks { read, ..ConversationMarks::default() };
        Shown {
            you: you(&Principal::local("a@example.com")),
            marks: HashMap::from([("t-1".to_owned(), marks)]),
            standing: standing.iter().map(|(id, standing)| ((*id).to_owned(), standing.clone())).collect(),
        }
    }

    #[test]
    fn a_task_goes_by_its_group_and_a_conversation_by_what_its_agent_is_doing() {
        let asked = Standing { waits: true, live: true, ..Standing::default() };
        let live = Standing { live: true, ..Standing::default() };
        let shown = shown(&[("2", asked), ("3", live), ("4", Standing::default())], 0);
        let items = [
            item("1", "delivered", false),
            item("2", "running", true),
            item("3", "you", true),
            item("4", "you", true),
            item("5", "you", false),
        ];
        let found: Vec<Value> = shown
            .sections(&items, Language::English)
            .into_iter()
            .map(|section| section["conversations"].clone())
            .collect();
        assert_eq!(found, [json!(["t-2", "t-5"]), json!(["t-3"]), json!(["t-4"]), json!(["t-1"])]);
    }

    #[test]
    fn it_is_unread_while_it_waits_for_the_person_and_moved_after_they_read_it() {
        let unread = |group: &str, read: i64| {
            let moved = Standing { at: 50, ..Standing::default() };
            shown(&[("1", moved)], read).conversation(&item("1", group, false))["unread"].clone()
        };
        assert_eq!([unread("you", 0), unread("you", 50), unread("running", 0)], [json!(1), json!(0), json!(0)]);
    }

    #[test]
    fn a_conversation_shows_what_was_said_last_and_is_unread_until_the_answer_is_read() {
        let said = |by_agent| Some(Said { at: 90, by_agent, text: "Olá".into() });
        let talk = |by_agent, read| {
            let talk = Standing { at: 50, said: said(by_agent), ..Standing::default() };
            shown(&[("1", talk)], read).conversation(&item("1", "running", true))
        };
        let answered = talk(true, 60);
        assert_eq!((&answered["unread"], &answered["updatedAt"]), (&json!(1), &json!(iso(90))));
        assert_eq!((&answered["last"]["author"], &answered["last"]["blocks"][0]["text"]), (&json!("w"), &json!("Olá")));
        assert_eq!([&talk(true, 90)["unread"], &talk(false, 0)["unread"]], [&json!(0), &json!(0)]);
        let begun = Standing { asked: Some("Uma pergunta inteira".into()), ..Standing::default() };
        let begun = shown(&[("1", begun)], 0).conversation(&item("1", "running", true));
        assert_eq!(begun["last"]["blocks"][0]["text"], "Uma pergunta inteira");
    }

    #[test]
    fn a_conversation_is_its_session_and_holds_the_tasks_opened_in_it() {
        let talk = Standing { session: Some("s-9".into()), ..Standing::default() };
        let task = Standing { within: Some("t-1".into()), at: 3, ..Standing::default() };
        let found = shown(&[("1", talk), ("2", task)], 0).conversation(&item("1", "you", true));
        assert_eq!((&found["task"], &found["items"], &found["session"]), (&Value::Null, &json!(["2"]), &json!("s-9")));
        let task = shown(&[], 0).conversation(&item("7", "running", false));
        assert_eq!((&task["task"], &task["items"], &task["session"]), (&json!("7"), &json!(["7"]), &Value::Null));
    }
}
