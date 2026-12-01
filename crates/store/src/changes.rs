use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use database::{Conn, Heard, Listener, tell};
use domain::workflow::ItemId;

use crate::{Result, Store};

const CHANNEL: &str = "items";

static MADE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub item: ItemId,
    pub version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changed {
    Item(Change),
    Again,
}

pub(crate) fn node() -> String {
    let made = MADE.fetch_add(1, Ordering::Relaxed);
    format!("{:x}-{:x}-{made:x}", std::process::id(), jiff::Timestamp::now().as_nanosecond())
}

pub(crate) fn told(conn: &mut dyn Conn, node: &str, item: &ItemId, version: u64) -> Result<()> {
    Ok(tell(conn, CHANNEL, &format!("{node} {version} {item}"))?)
}

fn read(text: &str, node: &str) -> Option<Change> {
    let mut parts = text.splitn(3, ' ');
    let writer = parts.next().filter(|writer| *writer != node)?;
    let version = parts.next()?.parse().ok().filter(|_| !writer.is_empty())?;
    Some(Change { item: ItemId::from(parts.next()?), version })
}

impl Store {
    pub fn node(&self) -> &str {
        &self.node
    }

    pub fn shared(&self) -> bool {
        self.database.shared()
    }

    pub fn listen_items(&self, hear: Arc<dyn Fn(Changed) + Send + Sync>) -> Result<Option<Listener>> {
        let node = self.node.clone();
        let heard = move |heard: Heard| match heard {
            Heard::Again => hear(Changed::Again),
            Heard::Told(text) => {
                if let Some(change) = read(&text, &node) {
                    hear(Changed::Item(change));
                }
            }
        };
        Ok(self.database.listen(CHANNEL, Arc::new(heard))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_read_from_the_text_of_another_server_and_never_from_one_s_own() {
        let change = Change { item: ItemId::from("i 1"), version: 7 };
        assert_eq!(read("other 7 i 1", "me"), Some(change));
        assert_eq!(read("me 7 i1", "me"), None);
        assert_eq!(read("other x i1", "me"), None);
        assert_eq!(read("", "me"), None);
        assert_ne!(node(), node());
    }
}
