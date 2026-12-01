use database::args;

use crate::ownership::ATTACHMENT;
use crate::{Result, Store};

const UNUSED: &str = "unused_attachment";
const GONE: &str = "";
const READER: &str = "attachment_reader";

impl Store {
    pub fn attachment_uploaded(&self, id: &str, owner: &str) -> Result<()> {
        self.write(|conn| {
            for (kind, owner) in [(ATTACHMENT, owner), (UNUSED, owner)] {
                conn.execute(
                    "INSERT INTO ownership (kind, id, owner) VALUES (?1, ?2, ?3)
                     ON CONFLICT (kind, id) DO UPDATE SET owner = excluded.owner",
                    args![kind, id, owner],
                )?;
            }
            Ok(())
        })
    }

    pub fn attachment_used(&self, id: &str) -> Result<bool> {
        self.write(|conn| {
            let owner: Option<String> =
                conn.one("SELECT owner FROM ownership WHERE kind = ?1 AND id = ?2", args![ATTACHMENT, id])?;
            if owner.as_deref() == Some(GONE) {
                return Ok(false);
            }
            conn.execute("DELETE FROM ownership WHERE kind = ?1 AND id = ?2", args![UNUSED, id])?;
            Ok(true)
        })
    }

    pub fn share_attachment(&self, id: &str, owner: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO ownership (kind, id, owner) VALUES (?1, ?2, ?3) ON CONFLICT (kind, id) DO NOTHING",
                args![READER, format!("{id}/{owner}"), owner],
            )?;
            Ok(())
        })
    }

    pub fn attachment_readers(&self, id: &str) -> Result<Vec<String>> {
        self.read(|conn| {
            let prefix = format!("{id}/");
            let rows = conn.query(
                "SELECT owner FROM ownership WHERE kind = ?1 AND SUBSTR(id, 1, LENGTH(?2)) = ?2 ORDER BY owner",
                args![READER, prefix],
            )?;
            Ok(rows.iter().map(|row| row.get(0)).collect::<database::Result<Vec<String>>>()?)
        })
    }

    pub fn unused_attachments(&self) -> Result<Vec<String>> {
        Ok(self.owned(UNUSED)?.into_iter().map(|(id, _)| id).collect())
    }

    pub fn abandon_attachment(&self, id: &str) -> Result<bool> {
        self.write(|conn| {
            let unused = conn.execute("DELETE FROM ownership WHERE kind = ?1 AND id = ?2", args![UNUSED, id])?;
            if unused == 0 {
                return Ok(false);
            }
            conn.execute("UPDATE ownership SET owner = ?3 WHERE kind = ?1 AND id = ?2", args![ATTACHMENT, id, GONE])?;
            Ok(true)
        })
    }

    pub fn forget_attachment(&self, id: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM ownership WHERE kind = ?1 AND id = ?2", args![ATTACHMENT, id])?;
            conn.execute("DELETE FROM ownership WHERE kind = ?1 AND id = ?2", args![UNUSED, id])?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::Store;
    use crate::ownership::ATTACHMENT;

    #[test]
    fn an_attachment_in_use_is_never_given_up_and_one_given_up_is_never_used() {
        let store = Store::in_memory(0).expect("store");
        store.attachment_uploaded("ab", "ana").expect("uploaded");
        store.attachment_uploaded("cd", "ana").expect("uploaded");
        assert_eq!(store.owner_of(ATTACHMENT, "ab").expect("owner"), "ana");
        assert!(store.attachment_used("ab").expect("used"));
        assert_eq!(store.unused_attachments().expect("unused"), ["cd"]);
        assert!(!store.abandon_attachment("ab").expect("in use"));
        assert!(store.abandon_attachment("cd").expect("abandoned"));
        assert!(!store.attachment_used("cd").expect("gone"));
        assert!(store.attachment_used("from before").expect("older than the marks"));
        assert!(!store.abandon_attachment("from before").expect("never marked"));
        store.share_attachment("ab", "group:a").expect("shared");
        store.share_attachment("ab", "group:a").expect("again");
        store.share_attachment("abc", "bia").expect("another");
        assert_eq!(store.attachment_readers("ab").expect("readers"), ["group:a"]);
        store.forget_attachment("cd").expect("forgotten");
        assert_eq!(store.recorded_owner(ATTACHMENT, "cd").expect("row"), None);
    }
}
