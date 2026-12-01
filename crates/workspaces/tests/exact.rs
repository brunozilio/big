#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use workspaces::{Clone, catch_up, Kind, Limits, Place, Problem, cloned, restore, save, seen};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = platform::git::command(dir)
        .args(["-c", "user.email=a@b", "-c", "user.name=a", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
}

fn fails(dir: &Path, args: &[&str]) {
    let out = platform::git::command(dir)
        .args(["-c", "user.email=a@b", "-c", "user.name=a"])
        .args(args)
        .env("GIT_EDITOR", "true")
        .output()
        .expect("git");
    assert!(!out.status.success(), "git {args:?} was expected to stop");
}

fn write(dir: &Path, name: &str, bytes: impl AsRef<[u8]>) {
    let file = dir.join(name);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, bytes).expect("write");
}

struct World {
    dir: tempfile::TempDir,
}

const SECRET: &str = ".env";

fn secret(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == SECRET)
}

fn limits() -> Limits<'static> {
    Limits { bytes: 50 << 20, files: 1000, secret: &secret, others: &|name| name.starts_with("other/") }
}

impl World {
    fn new() -> World {
        World { dir: tempfile::tempdir().expect("dir") }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn remote(&self) -> PathBuf {
        let (bare, seed) = (self.at("remote.git"), self.at("seed"));
        git(self.dir.path(), &["init", "-q", "--bare", "-b", "main", &bare.to_string_lossy()]);
        git(self.dir.path(), &["clone", "-q", &bare.to_string_lossy(), &seed.to_string_lossy()]);
        git(&seed, &["checkout", "-q", "-b", "main"]);
        for name in ["a.txt", "b.txt", "c.txt", "run.sh", "gone.txt", "staged-gone.txt", "dir/d.txt"] {
            write(&seed, name, format!("{name}\n1\n2\n3\n"));
        }
        write(&seed, ".gitignore", "ignored/\n*.log\n");
        write(&seed, ".gitattributes", "*.crlf text eol=crlf\n*.mix text\n");
        write(&seed, "w.crlf", "one\ntwo\n");
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "-qm", "first"]);
        git(&seed, &["push", "-q", "-u", "origin", "main"]);
        bare
    }

    fn clone(&self, name: &str) -> PathBuf {
        let folder = self.at(name).join("workspaces/ana/r1");
        let remote = self.at("remote.git");
        let asked = Clone {
            remote: &remote.to_string_lossy(),
            folder: &folder,
            owner: "ana",
            helper: "",
            partial: true,
            within: Duration::from_secs(60),
        };
        assert!(cloned(&asked).expect("cloned"));
        assert!(!cloned(&asked).expect("again"), "the second time it is there");
        folder
    }

    fn tree(&self, repository: &Path, name: &str, branch: &str) -> PathBuf {
        let path = self.at(name).join("worktrees/w");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        git(repository, &["worktree", "add", "-q", "-b", branch, &path.to_string_lossy()]);
        path
    }

    fn kept(&self, folder: &Path) -> workspaces::Kept {
        let room = self.at("room-one");
        save(seen(folder, &room, &limits()).expect("seen"), &room, 50 << 20).expect("saved")
    }

    fn put(&self, kept: &workspaces::Kept, folder: &Path, repository: Option<&Path>) -> Result<(), Problem> {
        std::fs::create_dir_all(folder.parent().expect("parent")).expect("dir");
        let place = Place { folder, repository, room: &self.at("room-two"), owner: "ana", helper: "" };
        restore(kept.file.path(), &place, &limits()).map(|_| ())
    }
}

fn files(root: &Path) -> Vec<(String, String)> {
    fn walk(root: &Path, at: &Path, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(at).expect("dir").flatten() {
            let path = entry.path();
            let name = path.strip_prefix(root).expect("inside").to_string_lossy().into_owned();
            let meta = std::fs::symlink_metadata(&path).expect("meta");
            if name.split('/').any(|part| part == ".git") || name.starts_with("ignored") || name.ends_with(".log") {
                continue;
            }
            if name.ends_with(SECRET) {
                continue;
            }
            if meta.is_dir() {
                walk(root, &path, found);
            } else if meta.file_type().is_symlink() {
                found.push((name, format!("-> {}", std::fs::read_link(&path).expect("link").display())));
            } else {
                found.push((name, format!("{}{:?}", mode(&meta), std::fs::read(&path).expect("read"))));
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, &mut found);
    found.sort();
    found
}

#[cfg(unix)]
fn mode(meta: &std::fs::Metadata) -> &'static str {
    use std::os::unix::fs::PermissionsExt as _;
    if meta.permissions().mode() & 0o100 == 0 { "" } else { "x" }
}

#[cfg(not(unix))]
fn mode(_: &std::fs::Metadata) -> &'static str {
    ""
}

fn status(dir: &Path) -> String {
    let shown = git(dir, &["status", "--porcelain=v2", "--branch", "--untracked-files=all", "--no-renames"]);
    shown.lines().filter(|line| !line.starts_with("# branch.ab") && !line.ends_with(SECRET)).collect::<Vec<_>>().join("\n")
}

fn same(one: &Path, other: &Path) {
    assert_eq!(files(one), files(other));
    assert_eq!(status(one), status(other));
    for asked in [
        vec!["ls-files", "--stage", "-v"],
        vec!["log", "--format=%H %s", "HEAD"],
        vec!["stash", "list", "--format=%H %gs"],
    ] {
        assert_eq!(git(one, &asked), git(other, &asked), "{asked:?}");
    }
}

#[cfg(unix)]
fn dirty(tree: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    write(tree, "new-commit.txt", "committed");
    git(tree, &["add", "-A"]);
    git(tree, &["commit", "-qm", "unpushed"]);
    write(tree, "a.txt", "staged\n");
    git(tree, &["add", "a.txt"]);
    write(tree, "a.txt", "staged and then changed\n");
    write(tree, "b.txt", "unstaged\n");
    write(tree, "dir/nova é.txt", "untracked");
    write(tree, "staged-new.txt", "x");
    git(tree, &["add", "staged-new.txt"]);
    write(tree, "later.txt", "intended");
    git(tree, &["add", "-N", "later.txt"]);
    write(tree, "mixed.mix", "a\r\nb\nc\r\n");
    write(tree, "w.crlf", "one\r\ntwo\nthree\r\n");
    std::fs::set_permissions(tree.join("run.sh"), std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::os::unix::fs::symlink("../a.txt", tree.join("dir/link")).expect("link");
    std::os::unix::fs::symlink("/nowhere/at/all", tree.join("dangling")).expect("link");
    std::fs::remove_file(tree.join("gone.txt")).expect("gone");
    git(tree, &["rm", "-q", "--cached", "staged-gone.txt"]);
    write(tree, "ignored/big.bin", "not kept");
    write(tree, "x.log", "not kept");
    write(tree, SECRET, "TOKEN=x");
    write(tree, "c.txt", "hidden from git\n");
    git(tree, &["update-index", "--assume-unchanged", "c.txt"]);
}

#[cfg(unix)]
#[test]
fn a_dirty_worktree_is_the_same_on_another_server() {
    let world = World::new();
    world.remote();
    let (here, there) = (world.clone("one"), world.clone("two"));
    let tree = world.tree(&here, "one", "big/x");
    write(&tree, "b.txt", "set aside\n");
    git(&tree, &["stash", "push", "-q"]);
    dirty(&tree);
    let before = status(&tree);
    let kept = world.kept(&tree);
    assert_eq!(status(&tree), before, "looking changes nothing");
    assert!(git(&here, &["for-each-ref"]).lines().all(|line| !line.contains("superseded")));
    assert_eq!(kept.manifest.parts[0].kind, Kind::Linked);
    assert_eq!(kept.manifest.excluded().secret, [SECRET]);
    assert!(kept.manifest.excluded().ignored.contains(&"ignored/".to_owned()));
    let other = world.at("two").join("worktrees/w");
    world.put(&kept, &other, Some(&there)).expect("restored");
    same(&tree, &other);
    assert!(!other.join(SECRET).exists() && !other.join("ignored").exists());
    assert_eq!(git(&other, &["branch", "--show-current"]), "big/x");
    git(&other, &["stash", "show", "-p", "stash@{0}"]);
    git(&there, &["fsck", "--no-dangling"]);
    let again = world.kept(&other);
    assert_eq!(again.manifest.parts[0].raw, kept.manifest.parts[0].raw);
}

#[test]
fn what_did_not_change_has_the_same_fingerprint_and_every_kind_of_change_another() {
    let world = World::new();
    world.remote();
    let here = world.clone("one");
    let tree = world.tree(&here, "one", "big/x");
    let room = world.at("room");
    let mut last = seen(&tree, &room, &limits()).expect("seen").manifest.fingerprint;
    assert_eq!(seen(&tree, &room, &limits()).expect("again").manifest.fingerprint, last);
    type Change = (&'static str, fn(&Path));
    let changes: [Change; 6] = [
        ("untracked", |tree| write(tree, "n.txt", "1")),
        ("untracked again", |tree| write(tree, "n.txt", "2")),
        ("staged", |tree| drop(git(tree, &["add", "n.txt"]))),
        ("committed", |tree| drop(git(tree, &["commit", "-qm", "n"]))),
        ("deleted", |tree| std::fs::remove_file(tree.join("a.txt")).expect("gone")),
        ("detached", |tree| drop(git(tree, &["checkout", "-q", "--detach"]))),
    ];
    for (name, change) in changes {
        change(&tree);
        let now = seen(&tree, &room, &limits()).expect("seen").manifest.fingerprint;
        assert_ne!(now, last, "{name}");
        last = now;
    }
    write(&tree, "x.log", "ignored");
    assert_eq!(seen(&tree, &room, &limits()).expect("seen").manifest.fingerprint, last);
    assert_eq!(std::fs::read_dir(&room).expect("room").count(), 0, "nothing is left behind");
}

fn conflicted(tree: &Path) {
    git(tree, &["checkout", "-q", "-b", "side"]);
    write(tree, "a.txt", "side\n");
    git(tree, &["commit", "-qam", "side"]);
    git(tree, &["checkout", "-q", "big/x"]);
    write(tree, "a.txt", "mine\n");
    git(tree, &["commit", "-qam", "mine"]);
}

#[test]
fn a_merge_in_the_middle_goes_on_and_ends_on_another_server() {
    let world = World::new();
    world.remote();
    let (here, there) = (world.clone("one"), world.clone("two"));
    let tree = world.tree(&here, "one", "big/x");
    conflicted(&tree);
    fails(&tree, &["merge", "side"]);
    let kept = world.kept(&tree);
    let other = world.at("two").join("worktrees/w");
    world.put(&kept, &other, Some(&there)).expect("restored");
    same(&tree, &other);
    assert!(git(&other, &["ls-files", "-u"]).lines().count() == 3, "the three sides are there");
    write(&other, "a.txt", "both\n");
    git(&other, &["add", "a.txt"]);
    git(&other, &["-c", "core.editor=true", "merge", "--continue"]);
    assert_eq!(git(&other, &["rev-list", "--parents", "-1", "HEAD"]).split(' ').count(), 3);
}

#[test]
fn a_rebase_in_the_middle_goes_on_and_ends_on_another_server() {
    let world = World::new();
    world.remote();
    let (here, there) = (world.clone("one"), world.clone("two"));
    let tree = world.tree(&here, "one", "big/x");
    conflicted(&tree);
    write(&tree, "later.txt", "x");
    git(&tree, &["add", "-A"]);
    git(&tree, &["commit", "-qm", "later"]);
    fails(&tree, &["rebase", "side"]);
    let kept = world.kept(&tree);
    let other = world.at("two").join("worktrees/w");
    world.put(&kept, &other, Some(&there)).expect("restored");
    same(&tree, &other);
    write(&other, "a.txt", "both\n");
    git(&other, &["add", "a.txt"]);
    git(&other, &["-c", "core.editor=true", "rebase", "--continue"]);
    assert_eq!(git(&other, &["branch", "--show-current"]), "big/x");
    assert_eq!(git(&other, &["log", "--format=%s", "-3"]), "later\nmine\nside");
}

#[test]
fn a_worktree_survives_the_branch_being_deleted_at_the_remote() {
    let world = World::new();
    let bare = world.remote();
    let (here, there) = (world.clone("one"), world.clone("two"));
    let tree = world.tree(&here, "one", "big/x");
    write(&tree, "n.txt", "n");
    git(&tree, &["add", "-A"]);
    git(&tree, &["commit", "-qm", "pushed"]);
    git(&tree, &["push", "-q", "-u", "origin", "big/x"]);
    let kept = world.kept(&tree);
    git(&bare, &["update-ref", "-d", "refs/heads/big/x"]);
    let other = world.at("two").join("worktrees/w");
    world.put(&kept, &other, Some(&there)).expect("restored");
    assert_eq!(git(&other, &["log", "--format=%s", "-1"]), "pushed");
    assert_eq!(git(&other, &["config", "branch.big/x.merge"]), "refs/heads/big/x");
}

#[test]
fn a_save_that_needs_what_the_remote_no_longer_has_says_so_and_leaves_nothing_wrong() {
    let world = World::new();
    let bare = world.remote();
    let here = world.clone("one");
    let tree = world.tree(&here, "one", "big/x");
    write(&tree, "n.txt", "n");
    git(&tree, &["add", "-A"]);
    git(&tree, &["commit", "-qm", "mine"]);
    let kept = world.kept(&tree);
    let seed = world.at("seed");
    git(&seed, &["checkout", "-q", "--orphan", "fresh"]);
    git(&seed, &["commit", "-qm", "rewritten"]);
    git(&seed, &["push", "-q", "--force", "origin", "fresh:main"]);
    git(&bare, &["reflog", "expire", "--expire=now", "--all"]);
    git(&bare, &["gc", "-q", "--prune=now"]);
    let there = world.clone("two");
    let other = world.at("two").join("worktrees/w");
    let refused = world.put(&kept, &other, Some(&there));
    assert!(matches!(refused, Err(Problem::Missing(_))), "{refused:?}");
    assert!(!other.exists());
}

#[test]
fn a_repository_without_a_remote_is_kept_whole() {
    let world = World::new();
    let here = world.at("one/project");
    std::fs::create_dir_all(&here).expect("dir");
    git(&here, &["init", "-q", "-b", "main"]);
    git(&here, &["config", "user.name", "Ana"]);
    write(&here, "a.txt", "a");
    git(&here, &["add", "-A"]);
    git(&here, &["commit", "-qm", "first"]);
    git(&here, &["branch", "kept"]);
    git(&here, &["tag", "v1"]);
    write(&here, "a.txt", "dirty");
    write(&here, "n.txt", "new");
    let kept = world.kept(&here);
    let there = world.at("two/workspaces/ana/p");
    world.put(&kept, &there, None).expect("restored");
    same(&here, &there);
    assert_eq!(git(&here, &["for-each-ref"]), git(&there, &["for-each-ref"]));
    assert_eq!(git(&there, &["config", "--local", "user.name"]), "Ana");
    let tree = world.tree(&here, "one", "big/x");
    write(&tree, "in-tree.txt", "t");
    let kept = world.kept(&tree);
    let other = world.at("two").join("worktrees/w");
    world.put(&kept, &other, Some(&there)).expect("restored");
    same(&tree, &other);
}

#[test]
fn a_plain_folder_is_kept_with_the_repositories_inside_it() {
    let world = World::new();
    let here = world.at("one/scratch/i1");
    write(&here, "notes/a.md", "a");
    write(&here, ".gitignore", "node_modules\n");
    write(&here, "node_modules/x.js", "x");
    let inner = here.join("inner");
    std::fs::create_dir_all(&inner).expect("dir");
    git(&inner, &["init", "-q", "-b", "main"]);
    write(&inner, "i.txt", "i");
    git(&inner, &["add", "-A"]);
    git(&inner, &["commit", "-qm", "inner"]);
    write(&inner, "i.txt", "changed");
    let unborn = here.join("unborn");
    std::fs::create_dir_all(&unborn).expect("dir");
    git(&unborn, &["init", "-q", "-b", "trunk"]);
    write(&unborn, "s.txt", "staged");
    git(&unborn, &["add", "-A"]);
    let kept = world.kept(&here);
    assert_eq!(kept.manifest.parts.iter().map(|part| part.kind).collect::<Vec<_>>(), [Kind::Plain, Kind::Repository, Kind::Repository]);
    let there = world.at("two/scratch/i1");
    world.put(&kept, &there, None).expect("restored");
    assert!(there.join("inner/i.txt").exists() && !there.join("node_modules").exists());
    same(&inner, &there.join("inner"));
    assert_eq!(git(&there.join("unborn"), &["symbolic-ref", "HEAD"]), "refs/heads/trunk");
    assert_eq!(git(&unborn, &["ls-files", "-s"]), git(&there.join("unborn"), &["ls-files", "-s"]));
}

#[test]
fn the_worktree_of_a_sub_agent_goes_with_the_one_it_was_made_in() {
    let world = World::new();
    world.remote();
    let (here, there) = (world.clone("one"), world.clone("two"));
    let tree = world.tree(&here, "one", "big/x");
    let inner = tree.join(".agent/worktrees/u1");
    git(&tree, &["worktree", "add", "-q", "--detach", &inner.to_string_lossy()]);
    write(&inner, "from-sub-agent.txt", "s");
    write(&inner, "a.txt", "changed by it\n");
    write(&tree, "b.txt", "changed by the main one\n");
    let kept = world.kept(&tree);
    assert_eq!(kept.manifest.parts.len(), 2);
    let other = world.at("two").join("worktrees/w");
    world.put(&kept, &other, Some(&there)).expect("restored");
    same(&inner, &other.join(".agent/worktrees/u1"));
    let common = |dir: &Path| dir.join(git(dir, &["rev-parse", "--git-common-dir"])).canonicalize().expect("common");
    assert_eq!(common(&other), common(&other.join(".agent/worktrees/u1")));
}

#[test]
fn a_tracked_file_that_holds_a_secret_goes_as_it_was_committed_and_is_named() {
    let world = World::new();
    world.remote();
    let repository = world.clone("one");
    let tree = world.tree(&repository, "one", "w");
    for name in ["edited", "staged", "both", "merged"] {
        write(&tree, &format!("{name}/{SECRET}"), "KEY=committed\n");
    }
    git(&tree, &["add", "-Af"]);
    git(&tree, &["commit", "-qm", "with secrets"]);
    write(&tree, &format!("edited/{SECRET}"), "KEY=edited\n");
    write(&tree, &format!("staged/{SECRET}"), "KEY=staged\n");
    write(&tree, &format!("both/{SECRET}"), "KEY=both staged\n");
    write(&tree, &format!("new/{SECRET}"), "KEY=new\n");
    git(&tree, &["add", "-f", "staged", "both", "new"]);
    write(&tree, &format!("both/{SECRET}"), "KEY=both edited\n");
    write(&tree, "a.txt", "staged too\n");
    git(&tree, &["add", "a.txt"]);
    let before = status(&tree);
    let kept = world.kept(&tree);
    assert_eq!(status(&tree), before, "the folder itself is left alone");
    let named = kept.manifest.excluded().secret;
    for name in ["edited", "staged", "both", "new"] {
        assert!(named.contains(&format!("{name}/{SECRET}")), "{named:?}");
    }
    let secrets = ["KEY=edited", "KEY=staged", "KEY=both staged", "KEY=both edited", "KEY=new"];
    let oids: Vec<String> = secrets
        .iter()
        .map(|text| {
            write(&world.at("other"), "x", format!("{text}\n"));
            git(world.dir.path(), &["hash-object", &world.at("other").join("x").to_string_lossy()])
        })
        .collect();
    let elsewhere = world.clone("two");
    let there = world.at("two").join("worktrees/w");
    world.put(&kept, &there, Some(&elsewhere)).expect("put");
    for name in ["edited", "staged", "both", "merged"] {
        assert_eq!(std::fs::read_to_string(there.join(name).join(SECRET)).expect("read"), "KEY=committed\n");
    }
    assert!(!there.join("new").join(SECRET).exists());
    let changed: Vec<String> = git(&there, &["diff", "--name-only", "HEAD"]).lines().map(str::to_owned).collect();
    assert_eq!(changed, ["a.txt"]);
    assert_eq!(git(&there, &["diff", "--cached", "--name-only"]), "a.txt");
    let held = git(&there, &["cat-file", "--batch-all-objects", "--batch-check=%(objectname)"]);
    assert!(oids.iter().all(|oid| !held.contains(oid.as_str())), "{held}");
}

#[test]
fn what_is_over_the_limit_is_refused_with_the_numbers() {
    let world = World::new();
    let folder = world.at("one/scratch/i1");
    write(&folder, "big.bin", vec![7_u8; 4096]);
    let small = Limits { bytes: 1000, ..limits() };
    match seen(&folder, &world.at("room"), &small) {
        Err(problem @ Problem::TooBig { bytes: 4096, most: 1000 }) => assert!(problem.lasting()),
        other => panic!("{other:?}"),
    }
    write(&folder, "b.txt", "b");
    let few = Limits { files: 1, ..limits() };
    assert!(matches!(seen(&folder, &world.at("room"), &few), Err(Problem::TooMany { files: 2, most: 1 })));
}

#[test]
fn a_saved_folder_is_never_put_over_another_one() {
    let world = World::new();
    let folder = world.at("one/scratch/i1");
    write(&folder, "a.txt", "a");
    let kept = world.kept(&folder);
    let there = world.at("two/scratch/i1");
    write(&there, "mine.txt", "mine");
    assert!(world.put(&kept, &there, None).is_err());
    assert_eq!(std::fs::read_to_string(there.join("mine.txt")).expect("kept"), "mine");
}

#[test]
fn a_clone_is_whole_or_is_not_there() {
    let world = World::new();
    let folder = world.at("one/workspaces/ana/r1");
    let gone = world.at("nothing.git");
    let asked = |remote: &str| {
        let within = Duration::from_secs(60);
        cloned(&Clone { remote, folder: &folder, owner: "ana", helper: "", partial: true, within })
    };
    assert!(asked(&gone.to_string_lossy()).is_err());
    assert!(!folder.exists(), "a folder never stands in for a repository");
    assert!(asked("ext::sh -c true").is_err());
    world.remote();
    write(&folder, "mine.txt", "mine");
    assert!(asked(&world.at("remote.git").to_string_lossy()).is_err(), "what was there is not replaced");
    std::fs::remove_dir_all(&folder).expect("removed");
    std::thread::scope(|scope| {
        let made: Vec<_> = (0..4).map(|_| scope.spawn(|| asked(&world.at("remote.git").to_string_lossy()))).collect();
        let made: Vec<bool> = made.into_iter().map(|one| one.join().expect("thread").expect("cloned")).collect();
        assert_eq!(made.into_iter().filter(|made| *made).count(), 1, "one clone, the others wait for it");
    });
    let other = world.at("another.git");
    git(world.dir.path(), &["init", "-q", "--bare", &other.to_string_lossy()]);
    assert!(asked(&other.to_string_lossy()).is_err(), "a copy of another repository does not stand in");
}

#[test]
fn a_clone_that_has_nothing_of_its_own_is_not_kept_and_one_with_changes_is_put_over_a_new_clone() {
    let world = World::new();
    world.remote();
    let here = world.clone("one");
    assert!(seen(&here, &world.at("room"), &limits()).expect("seen").pristine());
    git(&here, &["checkout", "-q", "-b", "mine"]);
    write(&here, "n.txt", "n");
    git(&here, &["add", "-A"]);
    git(&here, &["commit", "-qm", "mine"]);
    write(&here, "a.txt", "dirty");
    let kept = world.kept(&here);
    assert!(!kept.manifest.pristine());
    let there = world.at("two/workspaces/ana/r1");
    world.put(&kept, &there, None).expect("restored");
    same(&here, &there);
    git(&there, &["fetch", "-q", "origin"]);
}

#[test]
fn a_repository_without_a_remote_catches_up_with_another_server_and_never_loses_a_branch() {
    let world = World::new();
    let start = |name: &str| {
        let folder = world.at(name);
        std::fs::create_dir_all(&folder).expect("dir");
        folder
    };
    let here = start("one/project");
    git(&here, &["init", "-q", "-b", "main"]);
    write(&here, "a.txt", "a");
    git(&here, &["add", "-A"]);
    git(&here, &["commit", "-qm", "first"]);
    let there = world.at("two/project");
    world.put(&world.kept(&here), &there, None).expect("restored");
    let tree = world.tree(&there, "two", "other/x");
    write(&here, "b.txt", "b");
    git(&here, &["add", "-A"]);
    git(&here, &["commit", "-qm", "second"]);
    git(&here, &["branch", "extra"]);
    let kept = world.kept(&here);
    catch_up(kept.file.path(), &there, &world.at("room"), false).expect("caught up");
    assert_eq!(git(&there, &["log", "--format=%s"]), "second\nfirst");
    assert!(there.join("b.txt").exists() && tree.exists());
    assert_eq!(git(&there, &["rev-parse", "extra"]), git(&here, &["rev-parse", "extra"]));
    for (dir, name) in [(&here, "c.txt"), (&there, "d.txt")] {
        write(dir, name, name);
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", name]);
    }
    let kept = world.kept(&here);
    assert!(catch_up(kept.file.path(), &there, &world.at("room"), false).is_err(), "two ways");
    assert_eq!(git(&there, &["log", "-1", "--format=%s"]), "d.txt");
    write(&here, "a.txt", "dirty");
    assert!(catch_up(world.kept(&here).file.path(), &there, &world.at("room"), false).is_err(), "not committed");
}
