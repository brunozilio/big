use std::collections::HashMap;

use database::{Row, args};
use domain::principal::UserId;

use crate::{Result, Store};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConversationMarks {
    pub pinned: bool,
    pub muted: bool,
    pub read: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConversationMarked {
    pub pinned: Option<bool>,
    pub muted: Option<bool>,
    pub read: Option<i64>,
}

const COLUMNS: &str = "conversation, pinned, muted, read_at";

fn marks(row: &Row) -> database::Result<(String, ConversationMarks)> {
    let (pinned, muted): (i64, i64) = (row.get(1)?, row.get(2)?);
    Ok((row.get(0)?, ConversationMarks { pinned: pinned != 0, muted: muted != 0, read: row.get(3)? }))
}

impl Store {
    pub fn conversation_marks(&self, user: &UserId) -> Result<HashMap<String, ConversationMarks>> {
        self.read(|conn| {
            let sql = format!("SELECT {COLUMNS} FROM conversation_marks WHERE \"user\" = ?1");
            let rows = conn.query(&sql, args![user.as_str()])?;
            Ok(rows.iter().map(marks).collect::<database::Result<_>>()?)
        })
    }

    pub fn mark_conversation(&self, user: &UserId, conversation: &str, change: ConversationMarked) -> Result<()> {
        let (pinned, muted) = (change.pinned.map(i64::from), change.muted.map(i64::from));
        self.write(|conn| {
            conn.execute(
                "INSERT INTO conversation_marks (conversation, \"user\", pinned, muted, read_at)
                 VALUES (?1, ?2, COALESCE(?3, 0), COALESCE(?4, 0), COALESCE(?5, 0))
                 ON CONFLICT (conversation, \"user\") DO UPDATE SET
                   pinned = COALESCE(?3, conversation_marks.pinned),
                   muted = COALESCE(?4, conversation_marks.muted),
                   read_at = CASE WHEN ?5 > conversation_marks.read_at THEN ?5 ELSE conversation_marks.read_at END",
                args![conversation, user.as_str(), pinned, muted, change.read],
            )?;
            Ok(())
        })
    }

    pub fn forget_conversation_marks(&self, conversation: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM conversation_marks WHERE conversation = ?1", args![conversation])?;
            Ok(())
        })
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "a failed setup step stops the test")]
mod tests {
    use super::*;

    #[test]
    fn each_mark_changes_alone_belongs_to_one_person_and_the_read_time_never_goes_back() {
        let store = Store::in_memory(100).expect("store");
        let (ana, bia) = (UserId("ana".into()), UserId("bia".into()));
        let mark = |change| store.mark_conversation(&ana, "t-1", change).expect("marked");
        mark(ConversationMarked { pinned: Some(true), ..ConversationMarked::default() });
        mark(ConversationMarked { read: Some(9), ..ConversationMarked::default() });
        mark(ConversationMarked { muted: Some(true), read: Some(3), ..ConversationMarked::default() });
        let found = store.conversation_marks(&ana).expect("marks");
        assert_eq!(found.get("t-1"), Some(&ConversationMarks { pinned: true, muted: true, read: 9 }));
        assert!(store.conversation_marks(&bia).expect("marks").is_empty());
        mark(ConversationMarked { pinned: Some(false), ..ConversationMarked::default() });
        assert!(!store.conversation_marks(&ana).expect("marks")["t-1"].pinned);
        store.forget_conversation_marks("t-1").expect("forgotten");
        assert!(store.conversation_marks(&ana).expect("marks").is_empty());
    }
}
