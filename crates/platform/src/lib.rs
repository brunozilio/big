pub mod address;
pub mod atomic;
pub mod bounded;
pub mod child;
pub mod confine;
pub mod crypto;
pub mod opening;
pub mod environment;
pub mod file_lock;
pub mod git;
pub mod guard;
pub mod keychain;
pub mod memory;
pub mod named;
pub mod network;
pub mod parallel;
pub mod passkey;
pub mod password;
pub mod private_file;
pub mod runtime;
pub mod signing;
pub mod stop;
pub mod store;
pub mod sync;
pub mod typed;

#[cfg(unix)]
mod unix;

#[cfg(target_os = "linux")]
#[path = "linux/mod.rs"]
mod system;

#[cfg(target_os = "macos")]
#[path = "macos/mod.rs"]
mod system;

#[cfg(windows)]
#[path = "windows/mod.rs"]
mod system;

pub use bounded::{Bounds, Captured, Ended, Finished, Limits};
pub use child::Child;
pub use stop::Stop;
pub use system::*;
pub use tokio_util::sync::CancellationToken;

pub fn unique() -> String {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    match crypto::random(8) {
        Ok(bytes) => format!("{}{next:x}", crypto::hex(&bytes)),
        Err(_) => format!("{:016x}{next:x}", RandomState::new().hash_one(next)),
    }
}

pub fn this_process() -> &'static str {
    static NAMED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAMED.get_or_init(unique)
}

pub fn data_dir(name: &str, command: &str) -> Option<std::path::PathBuf> {
    system::data_dir_in(|key| std::env::var_os(key), std::env::home_dir(), name, command)
}

pub fn local_data_dir(name: &str, command: &str) -> Option<std::path::PathBuf> {
    system::local_data_dir_in(|key| std::env::var_os(key), std::env::home_dir(), name, command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_the_program_asked_for() {
        let command = command("git");
        assert_eq!(command.get_program(), "git");
        assert!(!NAME.is_empty());
    }
}
