#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(60);

fn big(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_big"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("share"))
        .output()
        .expect("started")
}

fn home() -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("home");
    let config = home.path().join(brand::DIR).join("config.toml");
    std::fs::create_dir_all(config.parent().expect("parent")).expect("dir");
    std::fs::write(config, "[server]\nport = 0\nopen_browser = false\nidle_seconds = 3\n").expect("config");
    home
}

fn address(folder: &Path) -> Option<PathBuf> {
    std::fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if entry.file_name() == "instance.url" {
            return Some(path);
        }
        path.is_dir().then(|| address(&path)).flatten()
    })
}

fn said(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

#[test]
fn a_command_starts_the_server_without_a_screen_uses_it_again_and_it_ends_by_itself() {
    let home = home();
    let listed = big(home.path(), &["models"]);
    assert!(listed.status.success(), "{}", said(&listed));
    assert!(said(&listed).contains("no connected provider listed a model"), "{}", said(&listed));
    let url = std::fs::read_to_string(address(home.path()).expect("a server is up")).expect("address");
    let items = big(home.path(), &["items", "--json"]);
    assert_eq!(String::from_utf8_lossy(&items.stdout).trim(), "[]", "{}", said(&items));
    let again = std::fs::read_to_string(address(home.path()).expect("still up")).expect("address");
    assert_eq!(url, again, "the same server answers");
    let since = Instant::now();
    while address(home.path()).is_some() {
        assert!(since.elapsed() < SOON, "an unused server ends by itself");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn a_server_is_used_only_after_signing_in_to_it() {
    let home = home();
    let refused = big(home.path(), &["items", "--server", "big.invalid"]);
    assert!(!refused.status.success());
    assert!(said(&refused).contains("login big.invalid"), "{}", said(&refused));
    let unsafe_one = big(home.path(), &["login", "http://big.invalid"]);
    assert!(!unsafe_one.status.success() && said(&unsafe_one).contains("https://"), "{}", said(&unsafe_one));
    let servers = big(home.path(), &["servers"]);
    assert_eq!(String::from_utf8_lossy(&servers.stdout).trim(), "* local");
    assert!(address(home.path()).is_none(), "none of these starts a server");
}
