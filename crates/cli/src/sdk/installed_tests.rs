#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use std::process::Command;

use super::*;

struct World {
    base: tempfile::TempDir,
    sdks: Sdks,
}

fn run(dir: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars().filter(|(name, _)| name.starts_with("GIT_")) {
        command.env_remove(name);
    }
    let identity =
        ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"];
    let done = command.arg("-C").arg(dir).args(identity).args(args).output().expect("git");
    assert!(done.status.success(), "{args:?}: {}", String::from_utf8_lossy(&done.stderr));
}

fn put(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

impl World {
    fn new() -> Self {
        let base = tempfile::tempdir().expect("folder");
        let sdks = Sdks::at(&base.path().join("data"));
        Self { base, sdks }
    }

    fn repo(&self) -> PathBuf {
        let repo = self.base.path().join("flow");
        std::fs::create_dir_all(&repo).expect("dir");
        run(&repo, &["init", "-q", "-b", "main"]);
        self.commit("agents/a.ts", "one");
        repo
    }

    fn commit(&self, path: &str, text: &str) {
        let repo = self.base.path().join("flow");
        put(&repo, path, text);
        run(&repo, &["add", "-A"]);
        run(&repo, &["commit", "-q", "-m", "x"]);
    }

    fn url(&self) -> String {
        format!("file://{}", self.base.path().join("flow").display())
    }

    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.base.path().join("data/links").join(path)).ok()
    }

    fn state(&self) -> Vec<String> {
        let mut found = Vec::new();
        for folder in ["data/links", "data/sdks"] {
            let Ok(entries) = std::fs::read_dir(self.base.path().join(folder)) else { continue };
            found.extend(entries.flatten().map(|entry| format!("{folder}/{}", entry.file_name().to_string_lossy())));
        }
        found.retain(|name| !name.ends_with(LOCK));
        found.sort();
        found
    }
}

fn wanted(source: &str) -> Wanted {
    Wanted { source: source.to_owned(), ..Wanted::default() }
}

#[test]
fn a_repository_is_cloned_listed_updated_only_when_its_commit_changed_and_uninstalled() {
    let world = World::new();
    let repo = world.repo();
    let told = world.sdks.install(&wanted(&world.url())).expect("install");
    assert!(told.starts_with("flow installed at "), "{told}");
    assert_eq!(world.read("flow/agents/a.ts").as_deref(), Some("one"));
    assert!(world.read("flow/.git/HEAD").is_none());
    let layers = content::linked_roots(&world.base.path().join("data/links"));
    assert_eq!(layers.iter().map(|layer| layer.name.as_str()).collect::<Vec<_>>(), ["flow"]);
    let listed = world.sdks.list();
    assert!(listed.starts_with("NAME") && listed.contains(&world.url()), "{listed}");
    assert!(world.sdks.install(&wanted(&world.url())).expect_err("twice").contains("sdk update flow"));
    assert_eq!(world.sdks.update(None).expect("same"), "flow is already up to date");
    for text in ["two", "three", "four"] {
        world.commit("agents/a.ts", text);
        assert!(world.sdks.update(Some("flow")).expect("update").starts_with("flow updated to "));
        assert_eq!(world.read("flow/agents/a.ts").as_deref(), Some(text));
    }
    let kept = std::fs::read_dir(world.base.path().join("data/sdks/flow")).expect("versions").count() - 1;
    assert_eq!(kept, 2, "the one in use and the one before it");
    assert_eq!(world.sdks.uninstall("flow").expect("uninstall"), "flow uninstalled");
    assert!(world.state().is_empty(), "{:?}", world.state());
    assert!(repo.join("agents/a.ts").is_file());
    assert_eq!(world.sdks.list(), "No SDK is installed.");
    assert_eq!(world.sdks.update(None).expect("none"), "No SDK is installed.");
    assert!(world.sdks.uninstall("flow").is_err() && world.sdks.update(Some("flow")).is_err());
}

#[test]
fn a_branch_a_tag_and_a_commit_are_installed_and_an_unknown_one_is_refused() {
    let world = World::new();
    let repo = world.repo();
    run(&repo, &["tag", "v1"]);
    run(&repo, &["checkout", "-q", "-b", "next"]);
    world.commit("agents/a.ts", "next");
    run(&repo, &["checkout", "-q", "main"]);
    world.commit("agents/a.ts", "two");
    let with = |reference: &str, name: &str| Wanted {
        reference: reference.to_owned(),
        name: Some(name.to_owned()),
        ..wanted(&world.url())
    };
    for (reference, name, text) in [("next", "a", "next"), ("v1", "b", "one"), ("main", "c", "two")] {
        world.sdks.install(&with(reference, name)).expect(reference);
        assert_eq!(world.read(&format!("{name}/agents/a.ts")).as_deref(), Some(text));
    }
    let commit = git::commit_of(&repo, "v1").expect("commit");
    world.sdks.install(&with(&commit, "d")).expect("commit");
    assert_eq!(world.read("d/agents/a.ts").as_deref(), Some("one"));
    let before = world.state();
    assert_eq!(world.sdks.install(&with("gone", "e")).expect_err("gone"), "Revision not found: gone");
    assert!(world.sdks.install(&with("--output=/tmp/x", "e")).is_err());
    assert_eq!(world.state(), before);
    world.commit("agents/a.ts", "three");
    let told = world.sdks.update(None).expect("update");
    assert!(told.contains("a is already up to date") && told.contains("c updated to"), "{told}");
}

#[test]
fn a_subfolder_is_the_layer_and_never_leaves_the_source() {
    let world = World::new();
    let repo = world.repo();
    world.commit("packages/kit/sdk/index.js", "kit");
    let sub = |path: &str| Wanted { path: path.to_owned(), name: Some("kit".into()), ..wanted(&world.url()) };
    for bad in ["../flow", "/etc", "packages/../../x", "-x", "missing", "agents/a.ts"] {
        assert!(world.sdks.install(&sub(bad)).is_err(), "{bad}");
        let live = Wanted { source: repo.display().to_string(), ..sub(bad) };
        assert!(world.sdks.install(&live).is_err(), "{bad} live");
    }
    assert!(world.state().is_empty(), "{:?}", world.state());
    world.sdks.install(&sub("packages/kit")).expect("install");
    assert_eq!(world.read("kit/sdk/index.js").as_deref(), Some("kit"));
    world.commit("packages/kit/sdk/index.js", "newer");
    world.sdks.update(None).expect("update");
    assert_eq!(world.read("kit/sdk/index.js").as_deref(), Some("newer"));
    std::os::unix::fs::symlink("/etc", repo.join("out")).expect("link");
    let live = Wanted { source: repo.display().to_string(), ..sub("out") };
    assert!(world.sdks.install(&Wanted { name: Some("l".into()), ..live }).is_err());
}

#[test]
fn a_failed_fetch_leaves_what_was_there() {
    let world = World::new();
    let repo = world.repo();
    world.sdks.install(&wanted(&world.url())).expect("install");
    let before = world.state();
    std::os::unix::fs::symlink("/etc/hosts", repo.join("agents/hosts.ts")).expect("link");
    world.commit("agents/b.ts", "b");
    assert!(world.sdks.update(None).expect_err("escapes").contains("leaves the repository"));
    assert_eq!(world.read("flow/agents/a.ts").as_deref(), Some("one"));
    run(&repo, &["rm", "-rq", "agents"]);
    world.commit("notes/x.md", "nothing to load");
    assert!(world.sdks.update(None).expect_err("not content").contains("sdk package"));
    world.commit("package.json", &serde_json::json!({ brand::COMMAND: { "content": "../.." } }).to_string());
    assert!(world.sdks.update(None).is_err());
    std::fs::remove_dir_all(&repo).expect("gone");
    assert!(world.sdks.update(None).is_err());
    assert_eq!(world.read("flow/agents/a.ts").as_deref(), Some("one"));
    assert_eq!(world.state(), before);
    let versions = std::fs::read_dir(world.base.path().join("data/sdks/flow")).expect("versions").count() - 1;
    assert_eq!(versions, 1, "no leftover of a failed fetch");
    let fresh = Wanted { name: Some("other".into()), ..wanted(&world.url()) };
    assert!(world.sdks.install(&fresh).is_err());
    assert_eq!(world.state(), before);
}

#[test]
fn a_folder_is_read_live_and_stays_after_uninstall() {
    let world = World::new();
    let repo = world.repo();
    let folder = repo.display().to_string();
    let revision = Wanted { reference: "main".into(), ..wanted(&folder) };
    assert!(world.sdks.install(&revision).expect_err("ref").contains("--ref needs a Git URL"));
    world.sdks.install(&wanted(&folder)).expect("install");
    put(&repo, "agents/a.ts", "edited");
    assert_eq!(world.read("flow/agents/a.ts").as_deref(), Some("edited"));
    assert!(world.sdks.update(None).expect("live").contains("needs no update"));
    world.sdks.uninstall("flow").expect("uninstall");
    assert!(repo.join("agents/a.ts").is_file() && world.read("flow/agents/a.ts").is_none());
}

#[test]
fn what_was_linked_before_is_listed_kept_and_removed_without_touching_its_folder() {
    let world = World::new();
    let repo = world.repo();
    let links = world.base.path().join("data/links");
    std::fs::create_dir_all(&links).expect("links");
    std::os::unix::fs::symlink(&repo, links.join("old name")).expect("link");
    std::os::unix::fs::symlink(world.base.path().join("gone"), links.join("broken")).expect("link");
    put(&links, "own/agents/x.ts", "x");
    put(&links, "plain", "x");
    let listed = world.sdks.list();
    assert!(listed.contains("old name") && listed.contains("broken") && listed.contains("own"), "{listed}");
    assert!(!listed.contains("plain"), "{listed}");
    let before = world.state();
    world.sdks.update(None).expect("nothing to do");
    assert_eq!(world.state(), before);
    world.sdks.uninstall("old name").expect("old");
    world.sdks.uninstall("broken").expect("broken");
    assert!(world.sdks.uninstall("own").expect_err("a real folder").contains("by hand"));
    assert!(repo.join("agents/a.ts").is_file() && links.join("own/agents/x.ts").is_file());
    for bad in ["../links", "..", ".", "", "a/b", "/etc", ".lock", "own/"] {
        assert!(world.sdks.uninstall(bad).is_err() && world.sdks.update(Some(bad)).is_err(), "{bad}");
    }
}

#[test]
fn a_name_or_a_source_that_could_do_harm_is_refused() {
    let world = World::new();
    world.repo();
    for name in ["../x", "a/b", ".x", "-x", "", "x y"] {
        assert!(world.sdks.install(&Wanted { name: Some(name.into()), ..wanted(&world.url()) }).is_err(), "{name}");
    }
    for source in ["--upload-pack=x", "ext::sh -c x", "ext::sh://x", "fd::17", ""] {
        assert!(world.sdks.install(&wanted(source)).is_err(), "{source}");
    }
    for source in ["https://u:secret@h.test/x.git", "HTTPS://secret@h.test/x", "ssh://u:secret@h.test/x"] {
        let error = world.sdks.install(&wanted(source)).expect_err("credentials");
        assert!(error.contains("credentials") && !error.contains("secret"), "{error}");
    }
    assert!(checked("ssh://git@h.test/x.git").is_ok() && checked("git@h.test:o/x.git").is_ok());
    assert!(is_url("git@h.test:o/x.git") && !is_url("./a:b") && !is_url("flow"));
    assert_eq!(name_from("git@h.test:o/x.git"), "x");
    assert_eq!(name_from("https://h.test/o/flow.git/"), "flow");
    assert!(world.state().is_empty(), "{:?}", world.state());
}

#[test]
fn the_old_use_of_install_points_to_package() {
    let world = World::new();
    let package = world.base.path().join("node_modules/@x/sdk");
    put(&package, "content/sdk/index.js", "x");
    put(&package, "agents/x.ts", "x");
    for source in [package.clone(), world.base.path().join("node_modules/@x/new")] {
        let error = world.sdks.install(&wanted(&source.display().to_string())).expect_err("refused");
        assert!(error.contains("sdk package"), "{error}");
    }
    let plain = world.base.path().join("plain");
    put(&plain, "readme.md", "x");
    let error = world.sdks.install(&wanted(&plain.display().to_string())).expect_err("not content");
    assert!(error.contains("sdk package"), "{error}");
    assert!(world.state().is_empty());
}

#[test]
fn a_repository_runs_nothing_when_it_is_installed() {
    let world = World::new();
    let repo = world.repo();
    let mark = world.base.path().join("ran");
    for hook in ["post-checkout", "post-merge", "reference-transaction"] {
        let script = format!("#!/bin/sh\ntouch {}\n", mark.display());
        put(&repo, &format!("hooks/{hook}"), &script);
        put(&repo, &format!(".git/hooks/{hook}"), &script);
    }
    put(&repo, ".gitattributes", "*.ts filter=evil\n");
    put(&repo, ".gitmodules", "[submodule \"m\"]\n\tpath = m\n\turl = ext::touch ran\n");
    world.commit("agents/b.ts", "b");
    let _ = std::fs::remove_file(&mark);
    world.sdks.install(&wanted(&world.url())).expect("install");
    assert!(!mark.exists());
}

#[test]
fn a_layer_that_holds_only_the_sdk_is_accepted_by_a_binary_with_no_content() {
    let world = World::new();
    let root = world.base.path().join("sdk");
    put(&root, "package.json", r#"{ "name": "x" }"#);
    put(&root, "sdk/index.js", "throw new Error('never run');");
    assert_eq!(recognized(&root, std::iter::empty()), Ok(()));
    assert!(recognized(world.base.path().join("sdk/sdk").as_path(), std::iter::empty()).is_err());
    let repo = world.repo();
    world.commit("sdk/package.json", r#"{ "name": "x" }"#);
    world.commit("sdk/sdk/index.js", "throw new Error('never run');");
    assert!(repo.is_dir());
    let wanted = Wanted { path: "sdk".into(), name: Some("sdk".into()), ..wanted(&world.url()) };
    world.sdks.install(&wanted).expect("install");
    assert!(world.read("sdk/sdk/index.js").is_some());
}
