mod archive;
mod edits;
mod kept;
mod local;
mod manifest;
mod pins;
mod running;
mod sync;
mod turns;

pub use archive::unpack;
pub use edits::Edits;
pub use kept::{Kept, SPACE};
pub use local::Local;
pub use manifest::{Manifest, Package, named};
pub use pins::Pinned;
pub use running::{asked_by, behind, editable, run, running, set_behind, share_edits, share_pins};
pub use sync::{Packages, Synced};
pub use turns::{Unready, turn_begins};

pub const CHANNEL: &str = "content_changed";

pub trait Reach: Send + Sync {
    fn database(&self) -> &database::Database;
}

pub fn tell(database: &database::Database) -> Result<(), String> {
    database.transact(|conn| database::tell(conn, CHANNEL, "packages")).map_err(|error| error.to_string())
}
