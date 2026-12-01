mod download;
mod framing;
mod hosted;
mod install;
mod keep;
mod kept;
mod launch;
mod pool;
mod process;
mod ready;
mod saved;
mod steps;

pub use framing::Framing;
pub use hosted::{Asked, Change, INSTALL_CALLS, Stopping, install_call, listed_processes, stop_call, which_asked};
pub use install::{
    Archive, Fetch, Installs, Listed, State as InstallState, Status as InstallStatus, Step, Wanted, plain, relative, stated,
};
pub use kept::at;
pub use launch::{IDLE, Launch, RETRY, TAKEN};
pub use pool::{Found, Lease, Opened, Pool, Status, Use, lease_url};
pub use process::{Matching, Process, Reply, RequestError, which};
pub use saved::{Keeper, Saved, Saving, fits, keep_saved, overtaken};
pub use ready::{answers_ok, free_port};

#[cfg(test)]
#[cfg(unix)]
mod tests;
