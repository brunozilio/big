#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use std::path::Path;
use std::process::{Command, Output};

fn put(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

fn sdk(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_big"))
        .arg("sdk")
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("share"))
        .output()
        .expect("started")
}

#[test]
fn the_sdk_verbs_work_whatever_the_content_is_and_run_none_of_it() {
    let home = tempfile::tempdir().expect("home");
    let layer = home.path().join("broken");
    put(&layer, "sdk/index.js", "throw new Error('evaluated');");
    put(&layer, "declarations/model-tiers.ts", "this is not typescript {{{");
    put(&layer, "agents/a.ts", "throw new Error('evaluated');");
    put(home.path(), &format!("{}/config.toml", brand::DIR), "not toml [[[");
    let before = sdk(home.path(), &["list"]);
    assert!(String::from_utf8_lossy(&before.stdout).contains("No SDK is installed."), "{before:?}");
    for (args, said) in [
        (vec!["install", "broken"], "broken installed"),
        (vec!["list"], "broken"),
        (vec!["update"], "needs no update"),
        (vec!["uninstall", "broken"], "broken uninstalled"),
        (vec!["list"], "No SDK is installed."),
    ] {
        let done = sdk(home.path(), &args);
        let (out, err) = (String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
        assert!(done.status.success() && out.contains(said), "{args:?}: {out} {err}");
        assert!(!err.contains("evaluated") && !err.contains("model-tiers"), "{args:?}: {err}");
    }
    assert!(layer.join("sdk/index.js").is_file());
}
