use database::{args, now_ms};
use domain::workflow::ItemId;

use crate::{Result, Store};

const QUEUE: &str = "queue";
const KEPT_MS: i64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queued {
    pub item: ItemId,
    pub waited_ms: i64,
}

impl Store {
    pub fn queue_item(&self, item: &ItemId) -> Result<()> {
        let put = self.database.transact(|conn| {
            let now = now_ms(conn)?;
            conn.execute(
                "INSERT INTO server_rows (kind, id, holder, body, until) VALUES (?1, ?2, '', ?3, ?4)
                 ON CONFLICT (kind, id) DO UPDATE SET until = excluded.until,
                 body = CASE WHEN server_rows.until >= ?5 THEN server_rows.body ELSE excluded.body END",
                args![QUEUE, item.as_str(), now.to_string(), now + KEPT_MS, now],
            )
        });
        put.map(|_| ()).map_err(Into::into)
    }

    pub fn dequeue_item(&self, item: &ItemId) -> Result<()> {
        self.remove_server_row(QUEUE, item.as_str(), "")
    }

    pub fn queued_items(&self) -> Result<Vec<Queued>> {
        let found = self.database.read(|conn| {
            let now = now_ms(conn)?;
            let sql = "SELECT q.id, q.body FROM server_rows q JOIN items i ON i.id = q.id
                WHERE q.kind = ?1 AND q.until >= ?2 AND i.ended = 0";
            let rows = conn.query(sql, args![QUEUE, now])?;
            let queued = rows.iter().map(|row| {
                let since = row.get::<String>(1)?.parse().unwrap_or(now);
                Ok(Queued { item: ItemId::from(row.get::<String>(0)?), waited_ms: (now - since).max(0) })
            });
            queued.collect::<database::Result<Vec<Queued>>>()
        });
        let mut found = found?;
        found.sort_by(|a, b| b.waited_ms.cmp(&a.waited_ms).then_with(|| a.item.cmp(&b.item)));
        Ok(found)
    }
}
