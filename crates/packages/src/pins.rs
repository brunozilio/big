use std::sync::Arc;

use content::generation::{Generation, Modules, Pin, Pins};
use database::{Conn, args};

use crate::Reach;

pub struct Pinned {
    reach: Arc<dyn Reach>,
}

impl std::fmt::Debug for Pinned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pinned").finish_non_exhaustive()
    }
}

struct Text {
    generation: String,
    modules: String,
}

fn found(conn: &mut dyn Conn, item: &str) -> database::Result<Option<Text>> {
    let row = conn.row(
        "SELECT content_pins.generation, content_bundles.modules FROM content_pins
         JOIN content_bundles ON content_bundles.digest = content_pins.digest WHERE content_pins.item = ?1",
        args![item],
    )?;
    row.map(|row| Ok(Text { generation: row.get(0)?, modules: row.get(1)? })).transpose()
}

fn read(text: &Text) -> Result<Pin, String> {
    let generation: Generation = serde_json::from_str(&text.generation).map_err(|error| error.to_string())?;
    let modules: Modules = serde_json::from_str(&text.modules).map_err(|error| error.to_string())?;
    Ok(Pin { generation, modules })
}

impl Pinned {
    pub fn open(reach: Arc<dyn Reach>) -> Result<Pinned, String> {
        crate::edits::prepared(reach.as_ref())?;
        Ok(Pinned { reach })
    }
}

struct Written {
    text: Text,
    digest: String,
}

fn written(pin: &Pin) -> Result<Written, String> {
    let modules = serde_json::to_string(&pin.modules).map_err(|error| error.to_string())?;
    let generation = serde_json::to_string(&pin.generation).map_err(|error| error.to_string())?;
    let digest = platform::crypto::hex(&platform::crypto::sha256(modules.as_bytes()));
    Ok(Written { text: Text { generation, modules }, digest })
}

fn insert(conn: &mut dyn Conn, item: &str, written: &Written) -> database::Result<()> {
    let now = database::now_ms(conn)?;
    conn.execute(
        "INSERT INTO content_bundles (digest, modules) VALUES (?1, ?2) ON CONFLICT (digest) DO NOTHING",
        args![written.digest, written.text.modules],
    )?;
    conn.execute(
        "INSERT INTO content_pins (item, generation, digest, pinned_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (item) DO UPDATE SET generation = excluded.generation, digest = excluded.digest,
         pinned_at = excluded.pinned_at",
        args![item, written.text.generation, written.digest, now],
    )?;
    unused(conn)
}

fn unused(conn: &mut dyn Conn) -> database::Result<()> {
    conn.execute(
        "DELETE FROM content_bundles WHERE NOT EXISTS
         (SELECT 1 FROM content_pins WHERE content_pins.digest = content_bundles.digest)",
        &[],
    )
    .map(drop)
}

impl Pins for Pinned {
    fn stamp(&self, item: &str) -> Result<Option<String>, String> {
        let found = self.reach.database().read(|conn| {
            conn.one("SELECT digest || ' ' || generation FROM content_pins WHERE item = ?1", args![item])
        });
        found.map_err(|error| error.to_string())
    }

    fn replace(&self, item: &str, pin: &Pin) -> Result<(), String> {
        let written = written(pin)?;
        self.reach.database().write(|conn| insert(conn, item, &written)).map_err(|error| error.to_string())
    }

    fn pinned(&self, item: &str) -> Result<Option<Pin>, String> {
        let text = self.reach.database().read(|conn| found(conn, item)).map_err(|error| error.to_string())?;
        text.as_ref().map(read).transpose()
    }

    fn pin(&self, item: &str, pin: &Pin) -> Result<Pin, String> {
        let written = written(pin)?;
        let there = self.reach.database().write(|conn| {
            let there = found(conn, item)?;
            if there.is_none() {
                insert(conn, item, &written)?;
            }
            Ok(there)
        });
        match there.map_err(|error| error.to_string())? {
            Some(there) => read(&there),
            None => Ok(pin.clone()),
        }
    }

    fn forget(&self, item: &str) -> Result<(), String> {
        let gone = self.reach.database().write(|conn| {
            if conn.execute("DELETE FROM content_pins WHERE item = ?1", args![item])? == 0 {
                return Ok(());
            }
            unused(conn)
        });
        gone.map_err(|error| error.to_string())
    }
}
