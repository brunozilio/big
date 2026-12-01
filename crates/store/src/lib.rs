mod ai_rules;
mod applications;
mod archive;
mod attachments;
mod audit;
mod audit_chain;
mod audit_delivery;
mod audit_row;
mod auth_devices;
mod branding;
mod browser_devices;
mod changes;
mod claims;
mod connections;
mod connector_calls;
mod connector_memory;
mod conversation_marks;
pub mod directory_pages;
mod error;
mod execution_numbers;
mod exposures;
mod factory;
pub mod fence;
mod format;
mod grants;
pub mod groups;
mod identity;
mod ledger;
mod legacy;
mod links;
mod loans;
mod log;
mod messages;
mod notices;
pub mod ownership;
mod passwords;
mod people;
mod preferences;
mod queue;
mod retention;
mod roles;
mod schema;
mod server_rows;
mod server_tokens;
mod service_accounts;
mod spend;
mod spend_holds;
mod sync;
mod work_places;

use std::path::Path;
use std::time::{Duration, Instant};

use database::{Conn, Database};

pub use applications::{
    Application, Binding, Bindings, Choice, Environment, Fields, Repository, plain_id, settled_id, watched,
};
pub use audit::{AuditFacets, AuditFilter, AuditPage, AuditRecord};
pub use audit_chain::{AuditVerified, GENESIS};
pub use audit_delivery::AuditDelivery;
pub use conversation_marks::{ConversationMarked, ConversationMarks};
pub use auth_devices::{AuthDevice, DeviceAsked, DeviceExchange, DeviceOpened, DeviceRequest, DeviceUser};
pub use browser_devices::BrowserDevice;
pub use changes::{Change, Changed};
pub use claims::Claim;
pub use connections::ConnectionRecord;
pub use loans::Lent;
pub use connector_calls::{ConnectorCall, ConnectorCalls};
pub use error::Error;
pub use factory::Generation;
pub use links::LinkOf;
pub use log::{Appending, Standing};
pub use messages::{Letter, Posted, Posting};
pub use notices::{Notice, Pending};
pub use spend_holds::{Ceiling, Hold};
pub use identity::{CodeCheck, Passkey};
pub use ledger::{SpendOf, SpendRow};
pub use ownership::OwnedIds;
pub use passwords::FirstAdmin;
pub use preferences::Preferences;
pub use queue::Queued;
pub use retention::{AuditForgotten, Forgotten};
pub use roles::HeldRole;
pub use server_rows::ServerRow;
pub use spend::Spent;
pub use sync::KeptEvent;
pub use work_places::{KeptRepository, KeptWork, LostWork, Offer, Opening, RepositorySource, Way, WorkPlace};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Store {
    database: Database,
    snapshot_every: u64,
    node: String,
    unreadable: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

impl Store {
    pub fn open(path: &Path, snapshot_every: u64) -> Result<Self> {
        Self::with_database(Database::sqlite(path)?, snapshot_every)
    }

    pub fn in_memory(snapshot_every: u64) -> Result<Self> {
        Self::with_database(Database::sqlite_in_memory()?, snapshot_every)
    }

    pub fn with_database(database: Database, snapshot_every: u64) -> Result<Self> {
        schema::migrate(&database)?;
        Ok(Self { database, snapshot_every, node: changes::node(), unreadable: std::sync::Mutex::default() })
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    fn read<T: Send>(&self, work: impl FnOnce(&mut dyn Conn) -> Result<T> + Send) -> Result<T> {
        self.run(false, work)
    }

    fn write<T: Send>(&self, work: impl FnOnce(&mut dyn Conn) -> Result<T> + Send) -> Result<T> {
        self.run(true, work)
    }

    fn run<T: Send>(&self, writes: bool, work: impl FnOnce(&mut dyn Conn) -> Result<T> + Send) -> Result<T> {
        let since = Instant::now();
        let mut kept = None;
        let guarded = |conn: &mut dyn Conn| {
            work(conn).map_err(|error| match error {
                Error::Database(inner) => inner,
                other => {
                    let shown = other.to_string();
                    kept = Some(other);
                    database::Error::decode(shown)
                }
            })
        };
        let done = if writes { self.database.write(guarded) } else { self.database.read(guarded) };
        tracing::event!(
            target: "timing", tracing::Level::DEBUG,
            timing = "store.query",
            held_us = micros(since.elapsed()),
            "timing"
        );
        match kept {
            Some(error) => Err(error),
            None => done.map_err(Error::from),
        }
    }
}

fn micros(spent: Duration) -> u64 {
    u64::try_from(spent.as_micros()).unwrap_or(u64::MAX)
}

fn signed(number: u64) -> Result<i64> {
    i64::try_from(number).map_err(|_| Error::OutOfRange(number.to_string()))
}

fn unsigned(number: i64) -> Result<u64> {
    u64::try_from(number).map_err(|_| Error::OutOfRange(number.to_string()))
}
