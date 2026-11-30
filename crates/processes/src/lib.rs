mod framing;
mod install;
mod kept;
mod launch;
mod pool;
mod process;
mod ready;
mod steps;

pub use framing::Framing;
pub use install::{
    Archive, Fetch, Installs, Listed, State as InstallState, Status as InstallStatus, Step, Wanted, plain, relative, stated,
};
pub use kept::at;
pub use launch::{IDLE, Launch, RETRY};
pub use pool::{Opened, Pool, Status};
pub use process::{Matching, Process, Reply, RequestError, which};
pub use ready::{answers_ok, free_port};

#[cfg(test)]
#[cfg(unix)]
mod tests;
