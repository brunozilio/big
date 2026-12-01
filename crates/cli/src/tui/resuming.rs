use std::path::PathBuf;

use app::{Link, SessionId};
use domain::conversation::Transcript;
use domain::trace::Record;

use super::app::{App, Msg};
use super::picker::{Picker, PickerKind};
use super::turn::Turn;

const BUSY: &str = "Wait for the agent to finish before going on with another conversation.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub id: SessionId,
    pub title: String,
    pub folder: PathBuf,
}

pub struct Resumed {
    pub conversation: Conversation,
    pub records: Result<Vec<Record>, String>,
}

fn all(client: &Link) -> Result<Vec<Conversation>, String> {
    let rows = client.sessions().map_err(|error| error.to_string())?;
    let shown = |row: domain::catalog::Listed| Conversation {
        title: row.title.unwrap_or_default().chars().filter(|letter| !letter.is_control()).collect(),
        id: row.session,
        folder: row.cwd,
    };
    Ok(rows.into_iter().map(shown).collect())
}

fn read(client: &Link, conversation: Conversation) -> Msg {
    let records = client.history(&conversation.id, &conversation.folder).map_err(|error| error.to_string());
    Msg::Resumed(Box::new(Resumed { conversation, records }))
}

pub fn open(app: &mut App) {
    if app.busy() {
        return app.transcript.notice(BUSY);
    }
    app.spawn(|client| Msg::Conversations(all(client)));
}

pub fn listed(app: &mut App, found: Result<Vec<Conversation>, String>) {
    match found {
        Err(error) => app.transcript.error(format!("Could not list the conversations: {error}")),
        Ok(found) if found.is_empty() => app.transcript.notice("There is no earlier conversation."),
        Ok(found) => {
            let home = std::env::home_dir();
            let place = |conversation: &Conversation| super::hints::home_relative(&conversation.folder, home.as_deref());
            let items = found.iter().map(|one| (one.title.clone(), place(one))).collect();
            app.overlays.picker = Some(Picker::new(PickerKind::Conversation, "Conversation", items, 0));
            app.catalog.conversations = found;
        }
    }
}

pub fn choose(app: &mut App, at: usize) {
    if let Some(conversation) = app.catalog.conversations.get(at).cloned() {
        app.spawn(move |client| read(client, conversation));
    }
}

pub fn begin(app: &mut App, id: &str) {
    if app.busy() {
        return app.transcript.notice(BUSY);
    }
    let id = id.to_owned();
    app.spawn(move |client| match all(client) {
        Err(error) => Msg::Error(error),
        Ok(found) => match found.into_iter().find(|conversation| conversation.id.0.starts_with(&id)) {
            Some(conversation) => read(client, conversation),
            None => Msg::Error(format!("There is no conversation {id}. /resume lists them.")),
        },
    });
}

pub fn arrived(app: &mut App, resumed: Resumed) {
    if app.busy() {
        return app.transcript.notice(BUSY);
    }
    let records = match resumed.records {
        Ok(records) => records,
        Err(error) => return app.transcript.error(format!("Could not read the conversation: {error}")),
    };
    let Some(model) = app.model().cloned() else {
        return app.transcript.error("Choose a model first: /model.");
    };
    app.new_session();
    let session = app.client.session(resumed.conversation.folder, model).resume(resumed.conversation.id);
    app.session.adopt(session);
    let mut transcript = Transcript::default();
    transcript.replay(&records);
    app.transcript = transcript;
    app.turn = Turn::default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::tests::{chat, engine, notices, screen, send, until};

    fn conversation() -> Conversation {
        Conversation { id: SessionId("s-1".into()), title: "fix the login".into(), folder: "/repo".into() }
    }

    #[test]
    fn earlier_conversations_are_picked_by_their_title_and_the_next_message_goes_on_with_it() {
        let engine = engine(vec![app::EngineEvent::Completed { duration_ms: 1, cost_usd: None }]);
        let (mut app, _data) = chat(&engine);
        listed(&mut app, Ok(vec![conversation()]));
        assert!(screen(&app).contains("fix the login"), "{}", screen(&app));
        app.overlays.picker = None;
        let records = vec![Record::Prompted { prompt: "fix the login".into(), at_ms: 1 }];
        arrived(&mut app, Resumed { conversation: conversation(), records: Ok(records) });
        assert!(screen(&app).contains("fix the login"), "{}", screen(&app));
        assert_eq!(app.session.id(), Some(SessionId("s-1".into())));
        send(&mut app, "and now the tests");
        until(&mut app, |app| !app.busy());
        let last = engine.requests().pop().expect("a request");
        assert_eq!(last.session.resume, Some(SessionId("s-1".into())));
        assert_eq!(last.session.cwd, std::path::Path::new("/repo"));
    }

    #[test]
    fn nothing_to_go_on_with_and_what_could_not_be_read_are_said() {
        let (mut app, _data) = chat(&engine(Vec::new()));
        listed(&mut app, Ok(Vec::new()));
        listed(&mut app, Err("gone".into()));
        arrived(&mut app, Resumed { conversation: conversation(), records: Err("cut".into()) });
        let said = notices(&app).join("\n");
        for wanted in ["no earlier conversation", "gone", "cut"] {
            assert!(said.contains(wanted), "{said}");
        }
        assert_eq!(app.session.id(), None);
    }
}
