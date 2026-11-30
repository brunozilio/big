mod files;
mod hub;
mod stream;

pub use files::{mime, save, upload};
pub use hub::{DISCONNECTED, DeviceInfo, Hub, Kind, OwnerOf, Resolved, none_connected, several};
pub use stream::{KEEP_ALIVE, hello, open, reply};

#[derive(Debug, Clone)]
pub struct Settings {
    pub call: std::time::Duration,
    pub pairing: std::time::Duration,
    pub upload_limit: u64,
    pub files: std::path::PathBuf,
}

impl Settings {
    pub fn configured(data: &std::path::Path) -> Self {
        let number = |text: &str, default: u64| text.trim().parse().unwrap_or(default);
        Self {
            call: std::time::Duration::from_secs(number(brand::relay::CALL_SECONDS.get(), 150)),
            pairing: std::time::Duration::from_secs(number(brand::relay::PAIRING_SECONDS.get(), 120)),
            upload_limit: number(brand::relay::UPLOAD_LIMIT_MB.get(), 10) * 1024 * 1024,
            files: data.join(brand::relay::FILES_FOLDER.get()),
        }
    }
}
