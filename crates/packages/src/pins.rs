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

impl Pins for Pinned {
    fn pinned(&self, item: &str) -> Result<Option<Pin>, String> {
        let text = self.reach.database().read(|conn| found(conn, item)).map_err(|error| error.to_string())?;
        text.as_ref().map(read).transpose()
    }

    fn pin(&self, item: &str, pin: &Pin) -> Result<Pin, String> {
        let modules = serde_json::to_string(&pin.modules).map_err(|error| error.to_string())?;
        let generation = serde_json::to_string(&pin.generation).map_err(|error| error.to_string())?;
        let digest = platform::crypto::hex(&platform::crypto::sha256(modules.as_bytes()));
        let kept = self.reach.database().write(|conn| {
            if let Some(there) = found(conn, item)? {
                return Ok(there);
            }
            let now = database::now_ms(conn)?;
            conn.execute(
                "INSERT INTO content_bundles (digest, modules) VALUES (?1, ?2) ON CONFLICT (digest) DO NOTHING",
                args![digest, modules],
            )?;
            conn.execute(
                "INSERT INTO content_pins (item, generation, digest, pinned_at) VALUES (?1, ?2, ?3, ?4)",
                args![item, generation, digest, now],
            )?;
            Ok(Text { generation: generation.clone(), modules: modules.clone() })
        });
        read(&kept.map_err(|error| error.to_string())?)
    }

    fn forget(&self, item: &str) -> Result<(), String> {
        let gone = self.reach.database().write(|conn| {
            conn.execute("DELETE FROM content_pins WHERE item = ?1", args![item])?;
            conn.execute(
                "DELETE FROM content_bundles WHERE digest NOT IN (SELECT digest FROM content_pins)",
                &[],
            )
        });
        gone.map(drop).map_err(|error| error.to_string())
    }
}
