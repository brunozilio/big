use std::time::{SystemTime, UNIX_EPOCH};

use database::{Conn, args};
use domain::workflow::{ItemId, WorkItem, WorkflowEvent, reduce};

use crate::links::LinkOf;
use crate::notices::Notice;
use crate::schema::next_seq;
use crate::{Result, Store, signed, unsigned};

#[derive(Debug, Clone, Copy, Default)]
pub struct Appending<'a> {
    pub events: &'a [WorkflowEvent],
    pub notices: &'a [Notice],
    pub link: Option<LinkOf<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub item: ItemId,
    pub version: u64,
    pub ended: bool,
    pub seq: i64,
}

impl<'a> Appending<'a> {
    pub fn of(events: &'a [WorkflowEvent]) -> Self {
        Self { events, ..Self::default() }
    }
}

impl Store {
    pub fn append(&self, item: &ItemId, events: &[WorkflowEvent]) -> Result<WorkItem> {
        self.fenced(|conn| {
            let before = current(conn, item)?.unwrap_or_default();
            self.written(conn, item, before, &Appending::of(events))
        })
    }

    pub fn append_at(&self, item: &ItemId, version: u64, events: &[WorkflowEvent]) -> Result<Option<WorkItem>> {
        self.append_with(item, version, &Appending::of(events))
    }

    pub fn append_with(&self, item: &ItemId, version: u64, what: &Appending<'_>) -> Result<Option<WorkItem>> {
        settled(self.fenced(|conn| match current(conn, item)? {
            Some(before) if before.version == version => self.written(conn, item, before, what).map(Some),
            _ => Ok(None),
        }))
    }

    pub fn create(&self, item: &ItemId, what: &Appending<'_>) -> Result<Option<WorkItem>> {
        settled(self.fenced(|conn| match current(conn, item)? {
            Some(_) => Ok(None),
            None => self.written(conn, item, WorkItem::default(), what).map(Some),
        }))
    }

    fn written(
        &self,
        conn: &mut dyn Conn,
        item: &ItemId,
        before: WorkItem,
        what: &Appending<'_>,
    ) -> Result<WorkItem> {
        if let Some(link) = &what.link {
            crate::links::hold(conn, item, link)?;
        }
        let state = logged(conn, item, (before, self.snapshot_every), what.events)?;
        crate::notices::kept(conn, what.notices)?;
        crate::changes::told(conn, &self.node, item, state.version)?;
        Ok(state)
    }

    pub fn versions_after(&self, seq: i64) -> Result<Vec<Standing>> {
        let rows: Vec<(String, i64, bool, i64)> = self.read(|conn| {
            let rows = conn.query(
                "SELECT id, version, ended, seq FROM items WHERE ended = 0 OR seq > ?1 ORDER BY seq, id",
                args![seq],
            )?;
            Ok(rows
                .iter()
                .map(|row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .collect::<database::Result<_>>()?)
        })?;
        rows.into_iter()
            .map(|(id, version, ended, seq)| {
                Ok(Standing { item: ItemId::from(id), version: unsigned(version)?, ended, seq })
            })
            .collect()
    }

    pub fn version_of(&self, item: &ItemId) -> Result<Option<u64>> {
        let found: Option<i64> =
            self.read(|conn| Ok(conn.one("SELECT version FROM items WHERE id = ?1", args![item.as_str()])?))?;
        found.map(unsigned).transpose()
    }

    pub fn load(&self, item: &ItemId) -> Result<Option<WorkItem>> {
        self.read(|conn| rebuilt(conn, item))
    }

    pub fn item(&self, item: &ItemId) -> Result<Option<WorkItem>> {
        let stored = self.read(|conn| stored(conn, item))?;
        match stored.map(|text| crate::legacy::item(&text)) {
            Some(Ok(state)) => Ok(Some(state)),
            Some(Err(_)) => self.heal(item),
            None => Ok(None),
        }
    }

    pub fn items(&self) -> Result<Vec<WorkItem>> {
        self.listed("SELECT id, state FROM items ORDER BY seq, id")
    }

    pub fn active_items(&self) -> Result<Vec<WorkItem>> {
        self.listed("SELECT id, state FROM items WHERE ended = 0 ORDER BY seq, id")
    }

    fn listed(&self, query: &str) -> Result<Vec<WorkItem>> {
        let rows: Vec<(String, String)> = self.read(|conn| {
            let rows = conn.query(query, &[])?;
            Ok(rows.iter().map(|row| Ok((row.get(0)?, row.get(1)?))).collect::<database::Result<_>>()?)
        })?;
        let mut items = Vec::with_capacity(rows.len());
        for (id, text) in rows {
            match crate::legacy::item(&text) {
                Ok(state) => items.push(state),
                Err(_) => match self.heal(&ItemId::from(id.as_str())) {
                    Ok(healed) => items.extend(healed),
                    Err(error) if error.unreadable() => self.skipped(&id, &error),
                    Err(error) => return Err(error),
                },
            }
        }
        Ok(items)
    }

    fn heal(&self, item: &ItemId) -> Result<Option<WorkItem>> {
        self.write(|conn| {
            let mine = stored(conn, item)?.is_none_or(|text| crate::format::of(&text) <= crate::format::FORMAT);
            let state = current(conn, item)?;
            if let Some(state) = state.as_ref().filter(|_| mine) {
                project(conn, item, state)?;
            }
            Ok(state)
        })
    }

    fn skipped(&self, item: &str, error: &crate::Error) {
        let mut told = self.unreadable.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if told.insert(item.to_owned()) {
            tracing::warn!(item, %error, "an item could not be read; it is left as it is");
        }
    }

    pub fn events(&self, item: &ItemId, after: u64) -> Result<Vec<(u64, WorkflowEvent)>> {
        self.read(|conn| events_after(conn, item, after))
    }

    pub fn timed_events(&self, item: &ItemId, after: u64) -> Result<Vec<(u64, i64, WorkflowEvent)>> {
        let rows = self.read(|conn| {
            let rows = conn.query(
                "SELECT seq, at, event FROM work_events WHERE item = ?1 AND seq > ?2 ORDER BY seq",
                args![item.as_str(), signed(after)?],
            )?;
            Ok(rows
                .iter()
                .map(|row| Ok((row.get::<i64>(0)?, row.get::<i64>(1)?, row.get::<String>(2)?)))
                .collect::<database::Result<Vec<_>>>()?)
        })?;
        rows.into_iter()
            .filter_map(|(seq, at, text)| match crate::legacy::event(&text) {
                Ok(Some(event)) => Some(unsigned(seq).map(|seq| (seq, at, event))),
                Ok(None) => None,
                Err(error) => Some(Err(error.into())),
            })
            .collect()
    }

    pub fn events_since(&self, marker: &str, at: i64) -> Result<Vec<(ItemId, u64, i64, WorkflowEvent)>> {
        let rows = self.read(|conn| {
            let rows = conn.query(
                "SELECT item, seq, at, event FROM work_events WHERE at >= ?1 AND event LIKE ?2 ORDER BY at, item, seq",
                args![at, format!("%\"{marker}\"%")],
            )?;
            Ok(rows
                .iter()
                .map(|row| Ok((row.get::<String>(0)?, row.get::<i64>(1)?, row.get::<i64>(2)?, row.get::<String>(3)?)))
                .collect::<database::Result<Vec<_>>>()?)
        })?;
        rows.into_iter()
            .filter_map(|(item, seq, at, text)| match crate::legacy::event(&text) {
                Ok(Some(event)) => Some(unsigned(seq).map(|seq| (ItemId::from(item.as_str()), seq, at, event))),
                Ok(None) => None,
                Err(error) => {
                    self.skipped(&item, &error.into());
                    None
                }
            })
            .collect()
    }

    pub fn snapshot_versions(&self, item: &ItemId) -> Result<Vec<u64>> {
        let versions: Vec<i64> = self.read(|conn| {
            Ok(conn.all("SELECT seq FROM snapshots WHERE item = ?1 ORDER BY seq", args![item.as_str()])?)
        })?;
        versions.into_iter().map(unsigned).collect()
    }
}

fn settled(outcome: Result<Option<WorkItem>>) -> Result<Option<WorkItem>> {
    match outcome {
        Err(error) if error.conflict() => Ok(None),
        other => other,
    }
}

fn logged(
    conn: &mut dyn Conn,
    item: &ItemId,
    (before, every): (WorkItem, u64),
    events: &[WorkflowEvent],
) -> Result<WorkItem> {
    let start = before.version;
    let at = now();
    let mut state = before;
    for event in events {
        state = reduce(state, event);
        conn.execute(
            "INSERT INTO work_events (item, seq, event, at) VALUES (?1, ?2, ?3, ?4)",
            args![item.as_str(), signed(state.version)?, crate::format::marked(event)?, at],
        )?;
    }
    if state.version != start {
        project(conn, item, &state)?;
    }
    if every > 0 && state.version / every > start / every {
        conn.execute(
            "INSERT INTO snapshots (item, seq, state) VALUES (?1, ?2, ?3)
             ON CONFLICT (item, seq) DO UPDATE SET state = excluded.state",
            args![item.as_str(), signed(state.version)?, crate::format::marked(&state)?],
        )?;
    }
    Ok(state)
}

fn stored(conn: &mut dyn Conn, item: &ItemId) -> Result<Option<String>> {
    Ok(conn.one("SELECT state FROM items WHERE id = ?1", args![item.as_str()])?)
}

pub(crate) fn current(conn: &mut dyn Conn, item: &ItemId) -> Result<Option<WorkItem>> {
    match stored(conn, item)?.map(|text| crate::legacy::item(&text)) {
        Some(Ok(state)) => Ok(Some(state)),
        Some(Err(_)) | None => rebuilt(conn, item),
    }
}

pub(crate) fn rebuilt(conn: &mut dyn Conn, item: &ItemId) -> Result<Option<WorkItem>> {
    let base = latest_snapshot(conn, item)?;
    let after = base.as_ref().map_or(0, |state| state.version);
    let rows = rows_after(conn, item, after)?;
    if base.is_none() && rows.is_empty() {
        return Ok(None);
    }
    let last = rows.last().map(|(seq, _)| unsigned(*seq)).transpose()?.unwrap_or(0);
    let mut state = base.unwrap_or_default();
    for (_, text) in &rows {
        if let Some(event) = crate::legacy::event(text)? {
            state = reduce(state, &event);
        }
    }
    state.version = state.version.max(last);
    Ok(Some(state))
}

fn latest_snapshot(conn: &mut dyn Conn, item: &ItemId) -> Result<Option<WorkItem>> {
    let rows =
        conn.query("SELECT seq, state FROM snapshots WHERE item = ?1 ORDER BY seq DESC", args![item.as_str()])?;
    for row in rows {
        let seq = unsigned(row.get(0)?)?;
        let decoded = crate::legacy::item(&row.get::<String>(1)?).ok();
        if let Some(state) = decoded.filter(|state| state.version == seq) {
            return Ok(Some(state));
        }
    }
    Ok(None)
}

fn project(conn: &mut dyn Conn, item: &ItemId, state: &WorkItem) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO items (id, workflow, parent, version, ended, state, seq) VALUES (?1, ?2, ?3, ?4, ?5, ?6, {})
             ON CONFLICT (id) DO UPDATE SET workflow = excluded.workflow, parent = excluded.parent,
             version = excluded.version, ended = excluded.ended, state = excluded.state
             WHERE items.version <= excluded.version",
            next_seq("items")
        ),
        args![
            item.as_str(),
            state.workflow,
            state.parent.as_ref().map(ItemId::as_str),
            signed(state.version)?,
            state.is_ended(),
            crate::format::marked(state)?,
        ],
    )?;
    Ok(())
}

fn rows_after(conn: &mut dyn Conn, item: &ItemId, after: u64) -> Result<Vec<(i64, String)>> {
    let rows = conn.query(
        "SELECT seq, event FROM work_events WHERE item = ?1 AND seq > ?2 ORDER BY seq",
        args![item.as_str(), signed(after)?],
    )?;
    Ok(rows.iter().map(|row| Ok((row.get(0)?, row.get(1)?))).collect::<database::Result<Vec<_>>>()?)
}

fn events_after(conn: &mut dyn Conn, item: &ItemId, after: u64) -> Result<Vec<(u64, WorkflowEvent)>> {
    rows_after(conn, item, after)?
        .into_iter()
        .filter_map(|(seq, text)| match crate::legacy::event(&text) {
            Ok(Some(event)) => Some(unsigned(seq).map(|seq| (seq, event))),
            Ok(None) => None,
            Err(error) => Some(Err(error.into())),
        })
        .collect()
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_write_made_for_another_version_of_the_item_is_refused_whole() {
        let store = Store::in_memory(0).expect("store");
        let id = ItemId::from("i1");
        let created =
            WorkflowEvent::ItemCreated { id: id.clone(), workflow: "flow".into(), parent: None, input: json!({}) };
        let read = store.append(&id, &[created]).expect("created").version;
        store.append(&id, &[WorkflowEvent::StatusSet("Doing".into())]).expect("moved");
        let late = [WorkflowEvent::StatusSet("Done".into()), WorkflowEvent::Named { title: "late".into() }];
        assert!(store.append_at(&id, read, &late).expect("asked").is_none());
        let kept = store.item(&id).expect("read").expect("item");
        assert_eq!((kept.status.as_deref(), kept.version), (Some("Doing"), read + 1));
        let done = store.append_at(&id, read + 1, &late).expect("asked").expect("written");
        assert_eq!((done.status.as_deref(), done.version), (Some("Done"), read + 3));
        assert!(store.append_at(&ItemId::from("nobody"), 0, &late).expect("asked").is_none());
    }

    fn raw(store: &Store, sql: &str, args: &[database::Value]) {
        store.write(|conn| Ok(conn.execute(sql, args).map(drop)?)).expect("raw");
    }

    fn text_of(store: &Store, sql: &str, id: &ItemId) -> String {
        store.read(|conn| Ok(conn.one::<String>(sql, args![id.as_str()])?)).expect("read").expect("kept")
    }

    const STATE: &str = "SELECT state FROM items WHERE id = ?1";

    fn made(store: &Store, name: &str) -> ItemId {
        let id = ItemId::from(name);
        let created =
            WorkflowEvent::ItemCreated { id: id.clone(), workflow: "flow".into(), parent: None, input: json!({}) };
        store.append(&id, &[created]).expect("created");
        id
    }

    fn newer_event(store: &Store, id: &ItemId, event: serde_json::Value) -> String {
        let insert = "INSERT INTO work_events (item, seq, event, at) VALUES (?1, 2, ?2, 0)";
        raw(store, insert, args![id.as_str(), event.to_string()]);
        let mut state: serde_json::Value = serde_json::from_str(&text_of(store, STATE, id)).expect("json");
        state["version"] = json!(2);
        state["format"] = json!(2);
        state["brand_new"] = json!({ "kept": true });
        raw(store, "UPDATE items SET state = ?2, version = 2 WHERE id = ?1", args![id.as_str(), state.to_string()]);
        state.to_string()
    }

    #[test]
    fn an_item_a_newer_server_wrote_is_neither_read_nor_rewritten_and_the_others_still_are() {
        let store = Store::in_memory(1).expect("store");
        let (known, strange, fielded) = (made(&store, "known"), made(&store, "strange"), made(&store, "fielded"));
        let variant = json!({ "type": "never_heard", "data": {}, "format": 2 });
        let field = json!({ "type": "named", "data": { "title": "t", "shade": "blue" }, "format": 2 });
        let kept = [(&strange, newer_event(&store, &strange, variant)), (&fielded, newer_event(&store, &fielded, field))];
        for (id, before) in &kept {
            assert!(store.item(id).is_err_and(|error| error.unreadable()));
            assert!(store.append(id, &[WorkflowEvent::Named { title: "mine".into() }]).is_err());
            assert!(store.append_at(id, 2, &[WorkflowEvent::Named { title: "mine".into() }]).is_err());
            assert_eq!(&text_of(&store, STATE, id), before);
            assert_eq!(store.snapshot_versions(id).expect("snapshots"), [1]);
        }
        let listed: Vec<ItemId> = store.items().expect("items").into_iter().map(|item| item.id).collect();
        assert_eq!(listed, std::slice::from_ref(&known));
        assert_eq!(store.active_items().expect("active").len(), 1);
        assert!(store.events_since("type", 0).is_ok());
        assert!(store.append(&known, &[WorkflowEvent::Named { title: "t".into() }]).is_ok());
    }

    #[test]
    fn a_newer_projection_of_events_this_server_knows_is_read_from_them_and_left_as_it_is() {
        let store = Store::in_memory(0).expect("store");
        let id = made(&store, "i1");
        let named = json!({ "type": "named", "data": { "title": "t" }, "format": 2 });
        let before = newer_event(&store, &id, named);
        assert_eq!(store.items().expect("items")[0].name.as_deref(), Some("t"), "rebuilt without the field it dropped");
        assert_eq!(text_of(&store, STATE, &id), before, "reading does not write over it");
        let after = store.append(&id, &[WorkflowEvent::Accepting { on: true }]).expect("what it adds loses no event");
        assert_eq!((after.version, after.name.as_deref()), (3, Some("t")));
        assert_eq!(crate::format::of(&text_of(&store, STATE, &id)), crate::format::FORMAT, "so a newer one rebuilds it");
    }

    #[test]
    fn what_an_older_server_projected_is_rebuilt_from_the_events_before_it_is_used() {
        let store = Store::in_memory(1).expect("store");
        let id = made(&store, "i1");
        store.append(&id, &[WorkflowEvent::Named { title: "t".into() }]).expect("named");
        let mut state: serde_json::Value = serde_json::from_str(&text_of(&store, STATE, &id)).expect("json");
        (state["format"], state["name"]) = (json!(0), json!(null));
        raw(&store, "UPDATE items SET state = ?2 WHERE id = ?1", args![id.as_str(), state.to_string()]);
        raw(&store, "UPDATE snapshots SET state = ?2 WHERE item = ?1 AND seq = 2", args![id.as_str(), state.to_string()]);
        assert_eq!(store.item(&id).expect("read").expect("item").name.as_deref(), Some("t"));
        assert_eq!(crate::format::of(&text_of(&store, STATE, &id)), crate::format::FORMAT, "and kept rebuilt");
    }

    #[test]
    fn an_item_kept_before_bindings_loads_its_lane_and_chosen_base_as_bindings() {
        let store = Store::in_memory(0).expect("store");
        let id = ItemId::from("old-2");
        let created =
            WorkflowEvent::ItemCreated { id: id.clone(), workflow: "flow".into(), parent: None, input: json!({}) };
        store.append(&id, &[created]).expect("created");
        let lane = json!({ "type": "branched", "data": { "name": "big/x" } });
        let base = json!({ "type": "base_chosen", "data": { "repository": "web", "base": "main" } });
        store
            .write(|conn| {
                for (seq, event) in [(2, &lane), (3, &base)] {
                    conn.execute(
                        "INSERT INTO work_events (item, seq, event, at) VALUES (?1, ?2, ?3, 0)",
                        args![id.as_str(), seq, event.to_string()],
                    )?;
                }
                let state: String =
                    conn.one("SELECT state FROM items WHERE id = ?1", args![id.as_str()])?.unwrap_or_default();
                let mut state: serde_json::Value = serde_json::from_str(&state)?;
                state["branch"] = json!("big/x");
                state["version"] = json!(3);
                conn.execute("UPDATE items SET state = ?1 WHERE id = ?2", args![state.to_string(), id.as_str()])?;
                Ok(())
            })
            .expect("an old item");
        let text = |item: &WorkItem, connection: &str, kind: &str| {
            item.bound(connection, kind).and_then(domain::workflow::Binding::text).map(str::to_owned)
        };
        let kept = store.item(&id).expect("item").expect("kept");
        assert_eq!(text(&kept, "", "branch").as_deref(), Some("big/x"), "the old projection keeps its lane");
        let rebuilt = store.load(&id).expect("rebuilt").expect("events");
        assert_eq!(text(&rebuilt, "", "branch").as_deref(), Some("big/x"));
        assert_eq!(text(&rebuilt, "web", "base").as_deref(), Some("main"));
        assert_eq!(store.events(&id, 0).expect("events").len(), 3);
        assert!(store.append(&id, &[WorkflowEvent::Named { title: "novo".into() }]).is_ok());
    }

    #[test]
    fn an_item_kept_with_a_retired_heads_up_still_loads() {
        let store = Store::in_memory(0).expect("store");
        let id = ItemId::from("old-1");
        let created =
            WorkflowEvent::ItemCreated { id: id.clone(), workflow: "flow".into(), parent: None, input: json!({}) };
        store.append(&id, &[created]).expect("created");
        let retired = json!({ "type": "heads_up", "data": {
            "step": "develop", "note": { "title": "Migração", "explain": "Altera tabelas.", "urgent": true }
        } });
        store
            .write(|conn| {
                conn.execute(
                    "INSERT INTO work_events (item, seq, event, at) VALUES (?1, 2, ?2, 0)",
                    args![id.as_str(), retired.to_string()],
                )?;
                let state: String =
                    conn.one("SELECT state FROM items WHERE id = ?1", args![id.as_str()])?.unwrap_or_default();
                let mut state: serde_json::Value = serde_json::from_str(&state)?;
                state["heads_up"] = json!({ "develop": { "title": "Migração", "explain": "x", "urgent": true } });
                state["version"] = json!(2);
                conn.execute("UPDATE items SET state = ?1 WHERE id = ?2", args![state.to_string(), id.as_str()])?;
                Ok(())
            })
            .expect("an old event and state");
        assert_eq!(store.events(&id, 0).expect("events").len(), 1, "the retired event is skipped");
        assert_eq!(store.timed_events(&id, 0).expect("timed").len(), 1);
        assert_eq!(store.item(&id).expect("item").map(|item| item.workflow), Some("flow".to_owned()));
        assert_eq!(store.load(&id).expect("rebuilt").map(|item| item.version), Some(2), "the old event still counts");
        let named = WorkflowEvent::Named { title: "novo".into() };
        assert!(store.append(&id, &[named]).is_ok(), "the item keeps going after the old event");
    }
}
