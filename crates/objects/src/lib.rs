mod access;
mod adopt;
mod body;
mod describe;
mod failure;
mod folder;
mod key;
mod local;
mod reference;
mod remote;
mod sending;
mod spool;
mod storage;
#[cfg(feature = "test-support")]
pub mod testing;

pub use access::{Access, marked, owner_marked};
pub use body::Body;
pub use describe::{Asked, Describe, Listed, Operation, Page, Request, Span};
pub use failure::{Failure, Result};
pub use key::{Key, file_name, hexadecimal};
pub use reference::{Reference, find_all};
pub use remote::Remote;
pub use spool::{Spool, Spooled};
pub use storage::{Blocking, Got, Meta, Objects, Put, Source, install, installed};

pub const ATTACHMENTS: &str = "attachments";
