use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use database::{Heard, Listener, tell};
use domain::workflow::ItemId;
use serde_json::{Value, json};
use store::ServerRow;
use tokio::sync::mpsc;

use crate::state::{Ctx, Shared, held};

pub const CHANNEL: &str = "live";
const OPENED: &str = "opened";
const GATHERED: Duration = Duration::from_millis(300);
const SAID_AGAIN: Duration = Duration::from_secs(3);
const MOST_UNSAID: usize = 500;
const MOST_TEXT: usize = 7_000;
const MOST_OPENED: usize = 5_000;

#[derive(Debug, Default)]
pub struct News {
    sessions: Mutex<BTreeSet<String>>,
    openers: Mutex<HashMap<String, BTreeSet<String>>>,
    waiting: tokio::sync::Notify,
    listener: OnceLock<Listener>,
    connected: AtomicBool,
    unsaid: Mutex<BTreeSet<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum New {
    Again,
    Item(String),
    Connections,
    Branding(String),
    Session(String),
    Opened { session: String, person: String },
}

fn said(shared: &Shared, news: &Value) {
    let Some(together) = shared.backend.peers.together() else { return };
    let text = format!("{} {news}", together.id);
    let told = together.store.database().transact(|conn| tell(conn, CHANNEL, &text));
    if let Err(error) = told {
        tracing::warn!(%error, "the other servers were not told of a change; it is said again");
        shared.news.unsaid(&together.id, text);
    }
}

impl News {
    fn unsaid(&self, from: &str, text: String) {
        let mut waiting = held(&self.unsaid);
        waiting.insert(text);
        if waiting.len() > MOST_UNSAID {
            *waiting = BTreeSet::from([format!("{from} {}", json!({ "again": true }))]);
        }
    }

    fn reads_again(&self, watched: bool) -> bool {
        self.connected.swap(true, Ordering::SeqCst) || watched
    }
}

fn say_again(shared: &Shared) {
    let Some(together) = shared.backend.peers.together() else { return };
    let waiting = std::mem::take(&mut *held(&shared.news.unsaid));
    let told = together.store.database().transact(|conn| waiting.iter().try_for_each(|text| tell(conn, CHANNEL, text)));
    if let Err(error) = told {
        tracing::debug!(%error, "the other servers are still not told of what changed");
        waiting.into_iter().for_each(|text| shared.news.unsaid(&together.id, text));
    }
}

async fn say_again_loop(ctx: Ctx) {
    loop {
        tokio::time::sleep(SAID_AGAIN).await;
        if !held(&ctx.news.unsaid).is_empty() {
            let shared = Arc::clone(&ctx);
            let _ = tokio::task::spawn_blocking(move || say_again(&shared)).await;
        }
    }
}

pub fn item(shared: &Shared, id: &ItemId) {
    said(shared, &json!({ "item": id.as_str() }));
}

pub fn connections(shared: &Shared) {
    said(shared, &json!({ "connections": true }));
}

pub fn branding(shared: &Shared, owner: &str) {
    said(shared, &json!({ "branding": owner }));
}

pub fn session(shared: &Shared, session: &str) {
    if shared.backend.peers.together().is_some() {
        shared.news.sessions.lock().unwrap_or_else(PoisonError::into_inner).insert(session.to_owned());
        shared.news.waiting.notify_one();
    }
}

fn opened_ms() -> i64 {
    i64::try_from(brand::server::OPENED_MINUTES.number(1..=10_080, 30)).unwrap_or(30) * 60_000
}

fn opened_by(shared: &Shared, session: &str, person: &str) {
    let mut openers = held(&shared.news.openers);
    openers.entry(session.to_owned()).or_default().insert(person.to_owned());
    if openers.len() > MOST_OPENED {
        openers.retain(|_, people| people.iter().any(|person| shared.live.viewed_by(person)));
    }
}

fn wanted(shared: &Shared, session: &str) -> bool {
    let openers = held(&shared.news.openers);
    openers.get(session).is_some_and(|people| people.iter().any(|person| shared.live.viewed_by(person)))
}

pub fn opened(shared: &Shared, session: &str, person: &str) {
    let Some(together) = shared.backend.peers.together() else { return };
    opened_by(shared, session, person);
    let row = ServerRow { id: format!("{person} {session}"), holder: String::new(), body: json!([person, session]).to_string() };
    if let Err(error) = together.store.put_server_row(OPENED, &row, opened_ms()) {
        tracing::warn!(%error, session, "the other servers do not follow this conversation");
    }
    said(shared, &json!({ "opened": session, "person": person }));
}

pub fn catch_up(shared: &Shared, person: &str) {
    let Some(together) = shared.backend.peers.together() else { return };
    caught_up(shared, together.store.server_rows_starting(OPENED, &format!("{person} ")), |who| who == person);
}

fn caught_up(shared: &Shared, rows: store::Result<Vec<ServerRow>>, wanted: impl Fn(&str) -> bool) {
    let rows = rows.unwrap_or_else(|error| {
        tracing::warn!(%error, "the conversations a person has open could not be read");
        Vec::new()
    });
    for row in rows {
        match serde_json::from_str::<(String, String)>(&row.body) {
            Ok((who, session)) if wanted(&who) => {
                opened_by(shared, &session, &who);
                shared.follow_here(&session);
            }
            _ => {}
        }
    }
}

fn read(id: &str, text: &str) -> Vec<New> {
    let Some((_, told)) = text.split_once(' ').filter(|(from, _)| *from != id) else { return Vec::new() };
    let told: Value = serde_json::from_str(told).unwrap_or_default();
    let text = |name: &str| told[name].as_str().map(str::to_owned);
    if let Some(listed) = told["sessions"].as_array() {
        return listed.iter().filter_map(Value::as_str).map(|session| New::Session(session.to_owned())).collect();
    }
    if told["again"] == true {
        return vec![New::Again];
    }
    let opened = text("opened").zip(text("person")).map(|(session, person)| New::Opened { session, person });
    let connections = (told["connections"] == true).then_some(New::Connections);
    let found = text("item").map(New::Item).or(text("branding").map(New::Branding)).or(opened).or(connections);
    found.into_iter().collect()
}

fn happened(shared: &Shared, new: New) {
    match new {
        New::Again => {
            if shared.news.reads_again(shared.live.watched()) {
                shared.live.resync();
            }
            let Some(together) = shared.backend.peers.together() else { return };
            caught_up(shared, together.store.server_rows(OPENED), |person| shared.live.viewed_by(person));
        }
        New::Item(id) => {
            if let Err(error) = crate::items::tell(shared, &ItemId::from(id.as_str())) {
                tracing::warn!(id, message = %error.message, "an item changed elsewhere could not be shown");
            }
        }
        New::Connections => shared.live.connections(),
        New::Branding(owner) => match crate::branding::current_for(&shared.backend.store, &owner) {
            Ok(branding) => shared.live.branding(&owner, branding),
            Err(error) => tracing::warn!(message = %error.message, "preferences changed elsewhere could not be shown"),
        },
        New::Session(session) => {
            if held(&shared.followed).contains_key(&session) {
                let _ = shared.nudge.send(session);
            } else if wanted(shared, &session) {
                shared.follow_here(&session);
            }
        }
        New::Opened { session, person } => {
            if shared.live.viewed_by(&person) {
                opened_by(shared, &session, &person);
                shared.follow_here(&session);
            }
        }
    }
}

async fn hear(ctx: Ctx, mut heard: mpsc::UnboundedReceiver<New>) {
    while let Some(first) = heard.recv().await {
        let mut news = BTreeSet::from([first]);
        while let Ok(more) = heard.try_recv() {
            news.insert(more);
        }
        let shared = Arc::clone(&ctx);
        let done = tokio::task::spawn_blocking(move || news.into_iter().for_each(|new| happened(&shared, new)));
        if let Err(error) = done.await {
            tracing::error!(%error, "what another server told could not be followed");
        }
    }
}

fn told_in_pieces(sessions: BTreeSet<String>) -> Vec<Vec<String>> {
    let mut pieces: Vec<Vec<String>> = Vec::new();
    let mut size = MOST_TEXT;
    for session in sessions {
        if size + session.len() + 3 > MOST_TEXT {
            pieces.push(Vec::new());
            size = 0;
        }
        size += session.len() + 3;
        if let Some(piece) = pieces.last_mut() {
            piece.push(session);
        }
    }
    pieces
}

async fn say_sessions(ctx: Ctx) {
    loop {
        ctx.news.waiting.notified().await;
        let sessions = std::mem::take(&mut *ctx.news.sessions.lock().unwrap_or_else(PoisonError::into_inner));
        let shared = Arc::clone(&ctx);
        let _ = tokio::task::spawn_blocking(move || {
            for piece in told_in_pieces(sessions) {
                said(&shared, &json!({ "sessions": piece }));
            }
        })
        .await;
        tokio::time::sleep(GATHERED).await;
    }
}

pub fn install(ctx: &Ctx) {
    let Some(together) = ctx.backend.peers.together().cloned() else { return };
    let (sender, heard) = mpsc::unbounded_channel();
    let reading = Arc::clone(&together);
    let listening = together.store.database().listen(
        CHANNEL,
        Arc::new(move |told| {
            let news = match told {
                Heard::Again => vec![New::Again],
                Heard::Told(text) => read(&reading.id, &text),
            };
            for new in news {
                let _ = sender.send(new);
            }
        }),
    );
    match listening {
        Ok(Some(listener)) => drop(ctx.news.listener.set(listener)),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "this server does not hear what the others show"),
    }
    tokio::spawn(hear(Arc::clone(ctx), heard));
    tokio::spawn(say_sessions(Arc::clone(ctx)));
    tokio::spawn(say_again_loop(Arc::clone(ctx)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_sessions_are_told_in_pieces_that_fit_in_a_notification() {
        let all: BTreeSet<String> = (0..1_000).map(|n| format!("session-{n:08}-{}", "x".repeat(30))).collect();
        let pieces = told_in_pieces(all.clone());
        assert!(pieces.iter().all(|piece| json!({ "sessions": piece }).to_string().len() < 7_800));
        assert_eq!(pieces.into_iter().flatten().collect::<BTreeSet<_>>(), all);
        assert!(told_in_pieces(BTreeSet::new()).is_empty());
    }

    #[test]
    fn pages_that_came_before_this_server_heard_the_others_read_everything_again() {
        assert!(News::default().reads_again(true));
        let news = News::default();
        assert!(!news.reads_again(false), "nobody was here to miss anything");
        assert!(news.reads_again(false), "a page that comes back may have missed what was told meanwhile");
    }

    #[test]
    fn what_could_not_be_told_is_kept_once_and_too_much_of_it_becomes_one_word() {
        let news = News::default();
        for n in 0..3 {
            news.unsaid("one", format!("one {}", json!({ "item": n.to_string() })));
            news.unsaid("one", format!("one {}", json!({ "item": n.to_string() })));
        }
        assert_eq!(held(&news.unsaid).len(), 3);
        for n in 0..=MOST_UNSAID {
            news.unsaid("one", format!("one {}", json!({ "item": n.to_string() })));
        }
        let waiting: Vec<String> = held(&news.unsaid).iter().cloned().collect();
        assert!(waiting.len() < MOST_UNSAID);
        assert!(waiting.iter().any(|text| read("two", text) == [New::Again]), "{waiting:?}");
    }
}
