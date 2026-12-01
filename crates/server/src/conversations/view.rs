use std::collections::HashMap;

use domain::Language;
use domain::principal::Principal;
use domain::workflow::WorkItem;
use orchestrator::ItemSummary;
use serde_json::{Value, json};
use store::ConversationMarks;

use crate::error::{ApiResult, Spoken, said};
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
    pub asked: bool,
    pub live: bool,
    pub group: &'static str,
    pub session: Option<String>,
    pub within: Option<String>,
    pub agent: Option<Value>,
}

#[derive(Debug)]
pub struct Shown {
    you: Value,
    marks: HashMap<String, ConversationMarks>,
    standing: HashMap<String, Standing>,
}

fn talked(shared: &Shared, item: &WorkItem) -> Option<Value> {
    let orchestrator = &shared.backend.orchestrator;
    let session = orchestrator::sessions_of(item).last().map(|found| found.session.clone());
    let chosen = item.input["agent"].as_str().map(str::to_owned);
    let name = chosen.or_else(|| orchestrator.session_agents(&session?).ok()?.first().map(|card| card.id.clone()))?;
    orchestrator.talker(&name).map(|found| super::people::agent(&found))
}

fn standing(shared: &Shared, summary: &ItemSummary, item: Option<&WorkItem>) -> Standing {
    let sessions = item.map(orchestrator::sessions_of).unwrap_or_default();
    let session = sessions.last().map(|found| found.session.clone());
    let live = summary.live || session.as_deref().is_some_and(|session| shared.chats.running(session));
    let asked = summary.asks > 0 || session.as_deref().is_some_and(|session| shared.chats.pending(session).is_some());
    Standing {
        at: summary.updated_at,
        asked,
        live,
        group: crate::item_view::group(summary.group),
        within: item.and_then(|item| item.input["conversation"].as_str().map(str::to_owned)),
        agent: item.and_then(|item| talked(shared, item)),
        session,
    }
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
        Ok(Shown {
            you: you(person),
            standing: standing.collect(),
            marks: shared.backend.store.conversation_marks(&person.user)?,
        })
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
        if standing.asked || opened.contains(&"you") {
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
        let unread = self.section(item) == "you" && standing.at > marks.read;
        let worker = standing.agent.clone().unwrap_or_else(|| worker(item));
        let (task, items) =
            if aside { (Value::Null, json!(self.opened(&id))) } else { (item["id"].clone(), json!([item["id"]])) };
        let last = json!({
            "id": format!("{id}-first"), "conversation": id, "at": item["createdAt"],
            "author": if aside { self.you["id"].clone() } else { worker["id"].clone() },
            "blocks": [if aside { json!({ "type": "text", "text": item["title"] }) } else { json!({ "type": "item", "item": item["id"], "title": item["title"] }) }],
        });
        json!({
            "id": id, "title": item["title"], "group": false, "origin": item["origin"], "task": task, "items": items,
            "session": if aside { json!(standing.session) } else { Value::Null }, "says": false,
            "members": [member(&self.you), member(&worker)], "last": last, "unread": i64::from(unread),
            "muted": marks.muted, "pinned": marks.pinned, "archived": !item["archivedAt"].is_null(),
            "updatedAt": iso(standing.at),
        })
    }
}

fn member(contact: &Value) -> Value {
    json!({ "contact": contact, "replies": null })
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
        let asked = Standing { asked: true, live: true, ..Standing::default() };
        let live = Standing { live: true, ..Standing::default() };
        let shown = shown(&[("2", asked), ("3", live), ("4", Standing::default())], 0);
        let items = [
            item("1", "delivered", false),
            item("2", "running", true),
            item("3", "you", true),
            item("4", "you", true),
            item("5", "you", false),
        ];
        let found: Vec<Value> =
            shown.sections(&items, Language::En).into_iter().map(|section| section["conversations"].clone()).collect();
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
    fn a_conversation_is_its_session_and_holds_the_tasks_opened_in_it() {
        let talk = Standing { session: Some("s-9".into()), ..Standing::default() };
        let task = Standing { within: Some("t-1".into()), at: 3, ..Standing::default() };
        let found = shown(&[("1", talk), ("2", task)], 0).conversation(&item("1", "you", true));
        assert_eq!((&found["task"], &found["items"], &found["session"]), (&Value::Null, &json!(["2"]), &json!("s-9")));
        let task = shown(&[], 0).conversation(&item("7", "running", false));
        assert_eq!((&task["task"], &task["items"], &task["session"]), (&json!("7"), &json!(["7"]), &Value::Null));
    }
}
