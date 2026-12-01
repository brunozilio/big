use std::sync::atomic::Ordering;
use std::time::Duration;

use domain::workflow::StepState;
use serde_json::json;
use store::{Application, Repository, RepositorySource};

use super::servers::{Cloud, Server, single, soon};
use super::*;
use crate::places::{self, Make, names};

const SOON: Duration = Duration::from_millis(300);

fn cloud(made: Option<Cloud>) -> Option<Cloud> {
    let mut cloud = made?;
    cloud.storage = Some(objects::testing::Place::start());
    let settings = places::Settings {
        every: None,
        sweep: None,
        wait: Duration::from_secs(40),
        clone: Duration::from_secs(30),
        ..places::Settings::from_config()
    };
    *cloud.places.lock().expect("places") = settings;
    Some(cloud)
}

macro_rules! scenarios {
    ($($name:ident),+ $(,)?) => {
        mod on_files {
            $(
                #[tokio::test(flavor = "multi_thread")]
                async fn $name() {
                    if let Some(cloud) = super::cloud(super::Cloud::files()) {
                        super::$name(&cloud).await;
                        cloud.over().await;
                    }
                }
            )+
        }

        mod on_postgres {
            $(
                #[tokio::test(flavor = "multi_thread")]
                #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
                async fn $name() {
                    if let Some(cloud) = super::cloud(super::Cloud::postgres()) {
                        super::$name(&cloud).await;
                        cloud.over().await;
                    }
                }
            )+
        }
    };
}

scenarios!(
    a_conversation_in_a_group_brings_the_repositories_of_every_application_of_that_group,
    a_conversation_in_another_server_still_has_the_other_repositories,
    a_dirty_worktree_of_a_server_that_stops_goes_on_in_another,
    what_was_saved_in_the_middle_of_a_step_is_there_after_a_server_dies,
    a_project_without_a_remote_goes_on_in_another_server,
    an_item_without_a_repository_goes_on_in_another_server,
    a_rewind_on_another_server_gives_the_step_the_folder_it_started_from,
    a_rewind_asked_while_another_server_works_waits_for_it,
    a_repository_that_cannot_be_obtained_is_a_clear_failure_and_never_an_empty_folder,
    work_over_the_limit_stays_where_it_is_and_says_why,
    work_over_the_limit_goes_on_from_its_last_save_when_the_person_asks,
    two_servers_never_work_in_one_folder_at_once,
    a_save_from_a_server_that_lost_the_folder_is_refused,
    work_of_someone_else_is_not_brought,
    only_what_is_saved_is_removed_from_a_disk,
    a_storage_that_refuses_keeps_the_item_from_going_on_from_older_work,
    a_conversation_goes_on_in_the_folder_it_had,
    a_conversation_on_an_application_goes_on_dirty_and_clean_in_a_server_with_an_empty_disk,
    a_conversation_kept_before_its_repository_was_recorded_is_brought_too,
    a_conversation_on_a_project_without_a_remote_goes_on_in_another_server,
    a_branch_made_in_the_repository_itself_goes_to_another_server,
    what_is_dirty_in_an_older_clean_clone_is_set_aside_first,
    work_that_could_not_be_saved_waits_for_its_server_and_goes_on_when_it_is_gone,
    a_server_that_dies_before_the_first_save_is_never_silent,
    a_folder_that_was_never_saved_starts_over_only_when_asked,
    a_save_that_is_not_there_can_be_started_over,
    the_first_save_comes_early,
    a_server_that_comes_back_saves_what_it_had,
    an_item_that_cannot_be_read_has_not_ended,
    what_was_overtaken_is_set_aside_a_few_times_only,
    a_rewind_asked_twice_keeps_the_second,
    a_save_whose_commit_is_unknown_keeps_what_it_sent,
    a_folder_that_breaks_while_it_opens_is_let_go,
    a_claim_that_cannot_be_renewed_is_lost_before_it_lapses,
    a_folder_another_server_of_the_same_disk_works_in_is_not_removed,
    a_full_disk_drops_only_what_is_saved_and_an_ended_item_is_forgotten_in_its_time,
);

fn git(dir: &Path, args: &[&str]) -> String {
    let out = platform::git::command(dir)
        .args(["-c", "user.email=a@b", "-c", "user.name=a"])
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn write(dir: &Path, name: &str, text: &str) {
    let file = dir.join(name);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

fn remote(cloud: &Cloud) -> PathBuf {
    let root = cloud.world.dir.path();
    let (bare, seed) = (root.join("remote.git"), root.join("seed"));
    git(root, &["init", "-q", "--bare", "-b", "main", &bare.to_string_lossy()]);
    git(root, &["clone", "-q", &bare.to_string_lossy(), &seed.to_string_lossy()]);
    git(&seed, &["checkout", "-q", "-b", "main"]);
    write(&seed, "a.txt", "one\n");
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-qm", "first"]);
    git(&seed, &["push", "-q", "-u", "origin", "main"]);
    bare
}

fn application(cloud: &Cloud, directory: &Path, remote: &str) -> Value {
    let store = cloud.world.store();
    let repository =
        Repository { id: "r1".into(), directory: directory.to_string_lossy().into_owned(), ..Repository::default() };
    let application =
        Application { id: "app".into(), name: "Loja".into(), repositories: vec![repository], ..Application::default() };
    store.save_application(&application).expect("application");
    store.set_owner(store::ownership::APPLICATION, "app", "ana").expect("owner");
    if !remote.is_empty() {
        let source = RepositorySource { owner: "ana".into(), id: "r1".into(), remote: remote.to_owned(), resources: false };
        store.keep_repository_source(&source).expect("source");
    }
    json!({ "title": "t", "owner": "ana", "application": { "id": "app", "name": "Loja" } })
}

fn bound(cloud: &Cloud) -> Value {
    let bare = remote(cloud);
    let directory = Path::new("/nowhere/one").join("workspaces/ana/r1");
    application(cloud, &directory, &bare.to_string_lossy())
}

async fn working(server: &Server) -> PathBuf {
    soon(|| server.engine.requests().last().map(|request| request.session.cwd.clone()).filter(|cwd| cwd.is_dir())).await
}

fn read(folder: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(folder.join(name)).ok()
}

const AGENT: &str = "const r = await ctx.agent(\"worker\", \"faça\"); return ctx.pass({ tree: r.worktree, branch: r.branch });";

async fn a_dirty_worktree_of_a_server_that_stops_goes_on_in_another(cloud: &Cloud) {
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    let body = "const r = await ctx.agent(\"worker\", \"faça\"); const ran = await ctx.exec(\"cat b.txt staged.txt; git branch --show-current; git status --short\", { cwd: r.worktree }); return ctx.pass({ tree: r.worktree, out: ran.stdout });";
    cloud.world.workflow("agent", &single("agent", body));
    let input = bound(cloud);
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("agent", input).expect("item");
    let tree = working(&a).await;
    assert!(tree.starts_with(cloud.data("a")), "cloned and worked on this server: {}", tree.display());
    write(&tree, "a.txt", "changed\n");
    write(&tree, "b.txt", "committed\n");
    git(&tree, &["add", "b.txt"]);
    git(&tree, &["commit", "-qm", "unpushed"]);
    write(&tree, "staged.txt", "staged\n");
    git(&tree, &["add", "staged.txt"]);
    write(&tree, "untracked.txt", "untracked\n");
    write(&tree, ".env", "TOKEN=x\n");
    a.kernel.stopped().await;
    let b = cloud.server("b").await;
    let item = ended(&b.kernel, &id).await;
    let resumed = b.engine.requests()[0].clone();
    let there = resumed.session.cwd.clone();
    assert_eq!(resumed.prompt.text, crate::agent::RESUME);
    assert_eq!(there, cloud.data("b").join("worktrees").join(tree.file_name().expect("name")));
    let told = resumed.session.append_system.unwrap_or_default();
    assert!(told.contains(&tree.to_string_lossy().into_owned()) && told.contains(".env"), "{told}");
    let done = output(&item)["data"].clone();
    let out = done["out"].as_str().unwrap_or_default().to_owned();
    assert!(out.contains("committed") && out.contains("staged") && out.contains("A  staged.txt"), "{out}");
    assert!(out.contains("M a.txt") && out.contains("?? untracked.txt"), "{out}");
    assert!(!out.contains(".env"), "what holds a secret is not taken: {out}");
    let branch = crate::git::head_of(&item, "r1");
    assert!(out.contains(&branch), "{out}");
    let bare = cloud.world.dir.path().join("remote.git");
    assert_eq!(git(&bare, &["log", "-1", "--format=%s", &branch]), "unpushed");
    let subjects = git(&bare, &["log", "--all", "--format=%s"]);
    assert!(subjects.lines().all(|subject| subject == "first" || subject == "unpushed"), "{subjects}");
}

async fn what_was_saved_in_the_middle_of_a_step_is_there_after_a_server_dies(cloud: &Cloud) {
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.places.lock().expect("places").every = Some(SOON);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let input = bound(cloud);
    let doomed = cloud.doomed("a");
    let id = doomed.create("agent", input);
    let tree = working(&doomed.server).await;
    write(&tree, "early.txt", "early\n");
    let store = cloud.world.store();
    let place = names::named(&cloud.data("a"), &tree).expect("a place");
    let object = || store.work_place(&place).ok().flatten().and_then(|row| row.work.object);
    let first = soon(object).await;
    write(&tree, "later.txt", "later\n");
    soon(|| object().filter(|object| *object != first)).await;
    let _dead = doomed.die();
    let b = cloud.server("b").await;
    ended(&b.kernel, &id).await;
    let there = b.engine.requests()[0].session.cwd.clone();
    let row = store.work_place(&place).expect("row").expect("kept");
    assert!(there.starts_with(cloud.data("b")));
    assert!(row.number >= 2, "{row:?}");
    let held = cloud.storage.as_ref().expect("storage").keys();
    let saves = held.iter().filter(|key| key.contains("work-saves/")).count();
    assert_eq!(saves, 1, "one save per folder is kept: {held:?}");
    let spec = places::spec(&b.kernel.shared, &b.kernel.item(&id).expect("item").expect("kept"), place, Make::Standing);
    let entered = places::enter(&b.kernel.shared, spec).await.expect("entered again");
    assert_eq!(read(&there, "early.txt").as_deref(), Some("early\n"));
    assert_eq!(read(&there, "later.txt").as_deref(), Some("later\n"));
    entered.settle().await;
}

const TWO: &str = r#"import { workflow, step, actions } from "sdk";
const one = step({ name: "one", async run(ctx) { const r = await ctx.agent("worker", "faça"); return ctx.pass({ tree: r.worktree }); } });
const two = step({ name: "two", async run(ctx) { const a = await ctx.waitHuman([actions(["approve"])]); const ran = await ctx.exec("ls; cat feito.txt; git log --format=%s"); return ctx.pass({ out: ran.stdout }); } });
export default workflow({ name: "two", steps: [one(), two()] });
"#;

const NAMED: &str = r#"import { workflow, step, actions } from "sdk";
const two = step({ name: "two", async run(ctx) { const r = await ctx.agent("worker", "faça"); await ctx.waitHuman([actions(["approve"])]); const ran = await ctx.exec("ls; cat feito.txt; git log --format=%s", { cwd: r.worktree }); await ctx.agent("worker", "leia " + r.worktree + "/a.txt"); return ctx.pass({ out: ran.stdout }); } });
export default workflow({ name: "two", steps: [two()] });
"#;

async fn a_project_without_a_remote_goes_on_in_another_server(cloud: &Cloud) {
    cloud.world.workflow("two", NAMED);
    let project = cloud.data("a").join("workspaces/ana/r1");
    std::fs::create_dir_all(&project).expect("dir");
    git(&project, &["init", "-q", "-b", "main"]);
    write(&project, "a.txt", "one\n");
    git(&project, &["add", "-A"]);
    git(&project, &["commit", "-qm", "only here"]);
    let input = application(cloud, &project, "");
    let a = cloud.server("a").await;
    *a.engine.state.write.lock().expect("write") = Some("feito.txt".into());
    let id = a.kernel.create_item("two", input).expect("item");
    until(&a.kernel, &id, WorkItem::waiting_human).await;
    a.kernel.stopped().await;
    std::fs::rename(cloud.data("a"), cloud.world.dir.path().join("gone")).expect("the disk is gone");
    let b = cloud.server("b").await;
    soon(|| b.kernel.shared.running(&id).then_some(())).await;
    b.kernel.human_input(&id, "two", "approve", json!({})).expect("answer");
    let out = output(&ended(&b.kernel, &id).await)["data"]["out"].as_str().unwrap_or_default().to_owned();
    assert!(out.contains("a.txt") && out.contains("mudou") && out.contains("agente\nonly here"), "{out}");
    let asked = b.engine.requests().last().expect("asked").prompt.text.clone();
    let trees = cloud.data("b").join("worktrees");
    assert!(asked.starts_with(&format!("leia {}/", trees.display())), "the former path is the one of this server: {asked}");
    let there = cloud.data("b").join("workspaces/ana/r1");
    assert_eq!(git(&there, &["log", "-1", "--format=%s", "main"]), "only here");
}

const PLAIN: &str = r#"import { workflow, step, actions } from "sdk";
const one = step({ name: "one", async run(ctx) { await ctx.exec("printf note > notes.txt; mkdir -p node_modules; printf x > node_modules/x; printf node_modules > .gitignore"); const r = await ctx.agent("worker", "faça", { inPlace: true }); return ctx.pass({ folder: r.folder }); } });
const two = step({ name: "two", async run(ctx) { await ctx.waitHuman([actions(["approve"])]); const ran = await ctx.exec("cat notes.txt; ls"); const r = await ctx.agent("worker", "de novo", { inPlace: true }); return ctx.pass({ out: ran.stdout, folder: r.folder }); } });
export default workflow({ name: "plain", steps: [one(), two()] });
"#;

async fn an_item_without_a_repository_goes_on_in_another_server(cloud: &Cloud) {
    cloud.world.workflow("plain", PLAIN);
    let a = cloud.server("a").await;
    *a.engine.state.write.lock().expect("write") = Some("feito.txt".into());
    let id = a.kernel.create_item("plain", json!({ "title": "t", "owner": "ana" })).expect("item");
    until(&a.kernel, &id, WorkItem::waiting_human).await;
    let scratch = a.engine.requests()[0].session.cwd.clone();
    assert_eq!(scratch, cloud.data("a").join("scratch").join(id.as_str()));
    a.kernel.stopped().await;
    let b = cloud.server("b").await;
    soon(|| b.kernel.shared.running(&id).then_some(())).await;
    b.kernel.human_input(&id, "two", "approve", json!({})).expect("answer");
    let done = output(&ended(&b.kernel, &id).await)["data"].clone();
    let out = done["out"].as_str().unwrap_or_default();
    assert!(out.starts_with("note") && !out.contains("node_modules"), "{out}");
    let there = cloud.data("b").join("scratch").join(id.as_str());
    assert_eq!(done["folder"].as_str(), there.to_str());
    assert_eq!(b.engine.requests()[0].session.cwd, there);
}

async fn a_rewind_on_another_server_gives_the_step_the_folder_it_started_from(cloud: &Cloud) {
    cloud.world.workflow("two", TWO);
    let input = bound(cloud);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    *a.engine.state.write.lock().expect("write") = Some("feito.txt".into());
    let id = a.kernel.create_item("two", input).expect("item");
    until(&b.kernel, &id, WorkItem::waiting_human).await;
    let owner_is_a = a.kernel.shared.running(&id);
    let first = if owner_is_a { &a } else { &b };
    let tree = first.engine.requests()[0].session.cwd.clone();
    assert!(tree.join("feito.txt").exists());
    *a.engine.state.write.lock().expect("write") = None;
    let other = if owner_is_a { &b } else { &a };
    other.kernel.rewind(&id, "one").await.expect("rewound");
    let ran = |item: &WorkItem| item.waiting_human() && item.steps.iter().any(|step| step.id == "one" && step.attempt == 2);
    until(&other.kernel, &id, ran).await;
    let again = first.engine.requests().last().expect("ran again").session.cwd.clone();
    assert!(!again.join("feito.txt").exists(), "it started from where the step had started");
    assert_eq!(read(&again, "a.txt").as_deref(), Some("one\n"));
}

async fn a_rewind_asked_while_another_server_works_waits_for_it(cloud: &Cloud) {
    cloud.world.workflow("two", TWO);
    let input = bound(cloud);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    *a.engine.state.write.lock().expect("write") = Some("feito.txt".into());
    let id = a.kernel.create_item("two", input).expect("item");
    let item = until(&b.kernel, &id, WorkItem::waiting_human).await;
    let place = format!("worktrees/{}", crate::repos::folder(&crate::git::head_of(&item, "r1"), "r1"));
    let spec = places::spec(&a.kernel.shared, &item, place.clone(), Make::Standing);
    let held = places::enter(&a.kernel.shared, spec.clone()).await.expect("held by a");
    *a.engine.state.write.lock().expect("write") = None;
    b.kernel.rewind(&id, "one").await.expect("asked");
    let store = cloud.world.store();
    assert!(store.work_place(&place).expect("row").expect("kept").work.reset.is_some() || !spec.path.join("feito.txt").exists());
    held.settle().await;
    let ran = |item: &WorkItem| item.waiting_human() && item.steps.iter().any(|step| step.id == "one" && step.attempt == 2);
    until(&b.kernel, &id, ran).await;
    assert!(!spec.path.join("feito.txt").exists());
    assert_eq!(store.work_place(&place).expect("row").expect("kept").work.reset, None);
}

async fn a_repository_that_cannot_be_obtained_is_a_clear_failure_and_never_an_empty_folder(cloud: &Cloud) {
    cloud.world.workflow("agent", &single("agent", AGENT));
    let missing = cloud.world.dir.path().join("missing.git");
    let directory = Path::new("/nowhere/one").join("workspaces/ana/r1");
    let input = application(cloud, &directory, &missing.to_string_lossy());
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("agent", input).expect("item");
    let item = until(&a.kernel, &id, |item| item.is_ended() || item.impediment.is_some()).await;
    let told = serde_json::to_string(&item).expect("json");
    assert!(told.contains("não pôde ser trazido para este servidor"), "{told}");
    assert_eq!(a.engine.runs(), 0, "no agent worked in an empty folder");
    assert!(!cloud.data("a").join("workspaces/ana/r1").exists());
    let trees = std::fs::read_dir(cloud.data("a").join("worktrees")).map_or(0, Iterator::count);
    assert_eq!(trees, 0);
}

async fn work_over_the_limit_stays_where_it_is_and_says_why(cloud: &Cloud) {
    cloud.world.workflow("two", TWO);
    cloud.places.lock().expect("places").bytes = 4096;
    let input = bound(cloud);
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("two", input).expect("item");
    until(&a.kernel, &id, WorkItem::waiting_human).await;
    let tree = a.engine.requests()[0].session.cwd.clone();
    write(&tree, "big.bin", &"x".repeat(10_000));
    let item = a.kernel.item(&id).expect("item").expect("kept");
    let place = names::named(&cloud.data("a"), &tree).expect("place");
    let spec = places::spec(&a.kernel.shared, &item, place.clone(), Make::Standing);
    let why = places::enter(&a.kernel.shared, spec).await.expect("entered").settle().await;
    assert!(why.as_deref().is_some_and(|why| why.contains("the limit is 4096")), "{why:?}");
    a.kernel.stopped().await;
    let b = cloud.server("b").await;
    soon(|| b.kernel.shared.running(&id).then_some(())).await;
    b.kernel.human_input(&id, "two", "approve", json!({})).expect("answer");
    let item = until(&b.kernel, &id, |item| item.impediment.is_some()).await;
    let reason = item.impediment.and_then(|found| found.reason).unwrap_or_default();
    assert!(reason.contains("the limit is 4096") && reason.contains("tente de novo para seguir"), "{reason}");
    assert!(!item.steps.iter().any(|step| step.state == StepState::Failed));
    assert!(!cloud.data("b").join(&place).exists(), "nothing stands in for it");
    crash(b.kernel).await;
    crash(a.kernel).await;
    let back = cloud.server("a").await;
    soon(|| back.kernel.shared.running(&id).then_some(())).await;
    back.kernel.rerun(&id).await.expect("rerun");
    ended(&back.kernel, &id).await;
    assert!(tree.join("big.bin").exists());
}

async fn work_over_the_limit_goes_on_from_its_last_save_when_the_person_asks(cloud: &Cloud) {
    cloud.world.workflow("two", TWO);
    cloud.places.lock().expect("places").bytes = 4096;
    let input = bound(cloud);
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("two", input).expect("item");
    until(&a.kernel, &id, WorkItem::waiting_human).await;
    let of_a = kept_by(&id, &a);
    write(&of_a.path, "big.bin", &"x".repeat(10_000));
    assert!(places::enter(&a.kernel.shared, of_a.clone()).await.expect("entered").settle().await.is_some());
    a.kernel.stopped().await;
    let b = cloud.server("b").await;
    soon(|| b.kernel.shared.running(&id).then_some(())).await;
    b.kernel.human_input(&id, "two", "approve", json!({})).expect("answer");
    until(&b.kernel, &id, |item| item.impediment.is_some()).await;
    b.kernel.rewind(&id, "two").await.expect("asked");
    until(&b.kernel, &id, |item| item.impediment.is_none() && item.waiting_human()).await;
    b.kernel.human_input(&id, "two", "approve", json!({})).expect("answer");
    let out = output(&ended(&b.kernel, &id).await)["data"]["out"].as_str().unwrap_or_default().to_owned();
    assert!(out.contains("a.txt") && !out.contains("big.bin"), "{out}");
    let of_b = kept_by(&id, &b);
    let row = cloud.world.store().work_place(&of_b.name).expect("row").expect("kept");
    assert!(row.work.lost.is_some_and(|lost| lost.why.contains("the limit is 4096")), "until an agent is told");
    crash(a.kernel).await;
    let back = cloud.server("a").await;
    let entered = places::enter(&back.kernel.shared, of_a.clone()).await.expect("what is too big does not hold it");
    assert!(!of_a.path.join("big.bin").exists());
    entered.settle().await;
    let parked = std::fs::read_dir(cloud.data("a").join("set-aside")).expect("moved away").count();
    assert_eq!(parked, 1);
}

async fn two_servers_never_work_in_one_folder_at_once(cloud: &Cloud) {
    let input = bound(cloud);
    cloud.world.workflow("two", TWO);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("two", input).expect("item");
    let item = until(&b.kernel, &id, WorkItem::waiting_human).await;
    let place = format!("worktrees/{}", crate::repos::folder(&crate::git::head_of(&item, "r1"), "r1"));
    for round in 0..3 {
        let one = {
            let (shared, item, place) = (Arc::clone(&a.kernel.shared), item.clone(), place.clone());
            tokio::spawn(async move { turn(&shared, &item, &place, &format!("a{round}.txt")).await })
        };
        let other = {
            let (shared, item, place) = (Arc::clone(&b.kernel.shared), item.clone(), place.clone());
            tokio::spawn(async move { turn(&shared, &item, &place, &format!("b{round}.txt")).await })
        };
        let (one, other) = (one.await.expect("a"), other.await.expect("b"));
        assert!(one.1 <= other.0 || other.1 <= one.0, "one after the other");
    }
    let spec = places::spec(&b.kernel.shared, &item, place, Make::Standing);
    let entered = places::enter(&b.kernel.shared, spec.clone()).await.expect("entered");
    for round in 0..3 {
        for server in ["a", "b"] {
            assert!(spec.path.join(format!("{server}{round}.txt")).exists(), "{server}{round} was lost");
        }
    }
    entered.settle().await;
}

async fn turn(
    shared: &Arc<crate::shared::Shared>,
    item: &WorkItem,
    place: &str,
    name: &str,
) -> (std::time::Instant, std::time::Instant) {
    let spec = places::spec(shared, item, place.to_owned(), Make::Standing);
    let path = spec.path.clone();
    let entered = places::enter(shared, spec).await.expect("entered");
    let began = std::time::Instant::now();
    tokio::time::sleep(Duration::from_millis(50)).await;
    write(&path, name, name);
    let over = std::time::Instant::now();
    assert_eq!(entered.settle().await, None);
    (began, over)
}

async fn a_save_from_a_server_that_lost_the_folder_is_refused(cloud: &Cloud) {
    let input = bound(cloud);
    cloud.world.workflow("two", TWO);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("two", input).expect("item");
    let item = until(&b.kernel, &id, WorkItem::waiting_human).await;
    let place = format!("worktrees/{}", crate::repos::folder(&crate::git::head_of(&item, "r1"), "r1"));
    let of_a = places::spec(&a.kernel.shared, &item, place.clone(), Make::Standing);
    let stale = places::enter(&a.kernel.shared, of_a.clone()).await.expect("held by a");
    write(&of_a.path, "stale.txt", "stale");
    let store = cloud.world.store();
    let taken = format!("place/{place}");
    let stolen = soon(|| {
        cloud.lapse(&taken);
        store.take_claim(&taken, "b", 8_000).ok().flatten()
    })
    .await;
    store.release_claim(&stolen).expect("released");
    let of_b = places::spec(&b.kernel.shared, &item, place.clone(), Make::Standing);
    let fresh = places::enter(&b.kernel.shared, of_b.clone()).await.expect("held by b");
    write(&of_b.path, "fresh.txt", "fresh");
    assert_eq!(stale.settle().await, None);
    assert_eq!(fresh.settle().await, None);
    let held = cloud.storage.as_ref().expect("storage").keys();
    assert_eq!(held.iter().filter(|key| key.contains("superseded-")).count(), 1, "set aside right away: {held:?}");
    let again = places::enter(&a.kernel.shared, of_a.clone()).await.expect("again on a");
    assert!(of_a.path.join("fresh.txt").exists() && !of_a.path.join("stale.txt").exists());
    again.settle().await;
    let held = cloud.storage.as_ref().expect("storage").keys();
    assert_eq!(held.iter().filter(|key| key.contains("superseded-")).count(), 1, "what it had is set aside: {held:?}");
}

async fn work_of_someone_else_is_not_brought(cloud: &Cloud) {
    let input = bound(cloud);
    cloud.world.workflow("two", TWO);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("two", input).expect("item");
    let item = until(&b.kernel, &id, WorkItem::waiting_human).await;
    let place = format!("worktrees/{}", crate::repos::folder(&crate::git::head_of(&item, "r1"), "r1"));
    let hers = places::spec(&b.kernel.shared, &item, place, Make::Standing);
    let theirs = places::Spec { owner: "bia".into(), ..hers.clone() };
    let refused = places::enter(&b.kernel.shared, theirs).await;
    assert!(matches!(&refused, Err(crate::agent::Failure::Blocked(_))), "{refused:?}");
    places::enter(&b.kernel.shared, hers).await.expect("its owner").settle().await;
}

async fn only_what_is_saved_is_removed_from_a_disk(cloud: &Cloud) {
    let input = bound(cloud);
    cloud.world.workflow("two", TWO);
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("two", input).expect("item");
    let item = until(&a.kernel, &id, WorkItem::waiting_human).await;
    let place = format!("worktrees/{}", crate::repos::folder(&crate::git::head_of(&item, "r1"), "r1"));
    let path = names::path(&cloud.data("a"), &place);
    let only = std::collections::BTreeSet::from([place.clone()]);
    write(&path, "unsaved.txt", "unsaved");
    places::let_go(&a.kernel.shared, &only);
    assert!(path.join("unsaved.txt").exists(), "what is not saved is never removed");
    let spec = places::spec(&a.kernel.shared, &item, place, Make::Standing);
    let entered = places::enter(&a.kernel.shared, spec.clone()).await.expect("entered");
    places::let_go(&a.kernel.shared, &only);
    assert!(path.exists(), "what is in use is never removed");
    entered.settle().await;
    places::let_go(&a.kernel.shared, &only);
    assert!(!path.exists());
    let entered = places::enter(&a.kernel.shared, spec).await.expect("brought back");
    assert!(path.join("unsaved.txt").exists());
    entered.settle().await;
}

async fn a_storage_that_refuses_keeps_the_item_from_going_on_from_older_work(cloud: &Cloud) {
    let input = bound(cloud);
    cloud.world.workflow("two", TWO);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let id = a.kernel.create_item("two", input).expect("item");
    let item = until(&a.kernel, &id, WorkItem::waiting_human).await;
    let place = format!("worktrees/{}", crate::repos::folder(&crate::git::head_of(&item, "r1"), "r1"));
    let of_a = places::spec(&a.kernel.shared, &item, place.clone(), Make::Standing);
    let entered = places::enter(&a.kernel.shared, of_a.clone()).await.expect("entered");
    write(&of_a.path, "new.txt", "new");
    let storage = cloud.storage.as_ref().expect("storage");
    storage.refuse(&[500; 40]);
    let why = entered.settle().await;
    assert!(why.is_some(), "it says that it was not saved");
    let of_b = places::spec(&b.kernel.shared, &item, place, Make::Standing);
    let of_b = places::Spec { wait: Duration::from_secs(2), ..of_b };
    let refused = places::enter(&b.kernel.shared, of_b.clone()).await;
    assert!(matches!(&refused, Err(crate::agent::Failure::Blocked(_))), "{refused:?}");
    storage.refuse(&[]);
    for _ in 0..20 {
        let entered = places::enter(&a.kernel.shared, of_a.clone()).await.expect("again");
        if entered.settle().await.is_none() {
            break;
        }
    }
    let entered = places::enter(&b.kernel.shared, of_b.clone()).await.expect("now it can");
    assert!(of_b.path.join("new.txt").exists());
    entered.settle().await;
}

async fn a_conversation_goes_on_in_the_folder_it_had(cloud: &Cloud) {
    let a = cloud.server("a").await;
    let folder = cloud.data("a").join("worktrees/terminal-c1");
    std::fs::create_dir_all(&folder).expect("dir");
    let stay = a.kernel.stay(&folder, "ana").await.expect("entered").expect("a managed folder");
    write(&folder, "draft.txt", "draft");
    drop(stay);
    soon(|| (!a.kernel.shared.places.holds("worktrees/terminal-c1")).then_some(())).await;
    let b = cloud.server("b").await;
    let there = cloud.data("b").join("worktrees/terminal-c1");
    assert!(b.kernel.stay(&there, "bia").await.is_err(), "someone else's");
    let stay = b.kernel.stay(&there, "ana").await.expect("entered");
    assert_eq!(read(&there, "draft.txt").as_deref(), Some("draft"));
    drop(stay);
    let nowhere = cloud.world.dir.path().join("never/was");
    assert!(b.kernel.stay(&nowhere, "ana").await.is_err(), "a folder that only another server has");
    let here = cloud.world.dir.path().to_path_buf();
    assert!(b.kernel.stay(&here, "ana").await.expect("a plain folder of this machine").is_none());
    soon(|| (!b.kernel.shared.places.holds("worktrees/terminal-c1")).then_some(())).await;
}

async fn a_full_disk_drops_only_what_is_saved_and_an_ended_item_is_forgotten_in_its_time(cloud: &Cloud) {
    let input = bound(cloud);
    cloud.world.workflow("two", TWO);
    {
        let mut settings = cloud.places.lock().expect("places");
        settings.disk = Some(1);
        settings.keep = Duration::ZERO;
    }
    let a = cloud.server("a").await;
    let saved = a.kernel.create_item("two", input.clone()).expect("item");
    until(&a.kernel, &saved, WorkItem::waiting_human).await;
    let dirty = a.kernel.create_item("two", input).expect("item");
    until(&a.kernel, &dirty, WorkItem::waiting_human).await;
    let path = |id: &ItemId| {
        let item = a.kernel.item(id).expect("item").expect("kept");
        let name = format!("worktrees/{}", crate::repos::folder(&crate::git::head_of(&item, "r1"), "r1"));
        names::path(&cloud.data("a"), &name)
    };
    let (kept, gone) = (path(&dirty), path(&saved));
    assert_ne!(kept, gone);
    write(&kept, "unsaved.txt", "unsaved");
    soon(|| (!a.kernel.shared.places.holds(&names::named(&cloud.data("a"), &kept).expect("name"))).then_some(())).await;
    places::swept(&a.kernel.shared).await;
    assert!(!gone.exists(), "a full disk drops what is saved");
    assert!(kept.join("unsaved.txt").exists(), "and never what is not");
    assert!(cloud.data("a").join("workspaces/ana/r1").exists(), "nor the clone in use");
    let store = cloud.world.store();
    assert_eq!(store.work_places_of(saved.as_str()).expect("rows").len(), 1, "an open item keeps its saves");
    a.kernel.cancel(&saved).expect("cancelled");
    soon(|| (!a.kernel.shared.running(&saved)).then_some(())).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    places::swept(&a.kernel.shared).await;
    assert!(store.work_places_of(saved.as_str()).expect("rows").is_empty());
    assert_eq!(store.work_places_of(dirty.as_str()).expect("rows").len(), 1);
    let held = cloud.storage.as_ref().expect("storage").keys();
    assert_eq!(held.iter().filter(|key| key.contains("work-saves/")).count(), 1, "{held:?}");
}

fn kept_by(item: &ItemId, server: &Server) -> places::Spec {
    let kept = server.kernel.item(item).expect("item").expect("kept");
    let place = format!("worktrees/{}", crate::repos::folder(&crate::git::head_of(&kept, "r1"), "r1"));
    places::spec(&server.kernel.shared, &kept, place, Make::Standing)
}

async fn waiting(cloud: &Cloud, server: &Server) -> ItemId {
    let input = bound(cloud);
    cloud.world.workflow("two", TWO);
    let id = server.kernel.create_item("two", input).expect("item");
    until(&server.kernel, &id, WorkItem::waiting_human).await;
    id
}

async fn let_go(server: &Server, place: &str) {
    soon(|| (!server.kernel.shared.places.holds(place)).then_some(())).await;
}

async fn cloned(cloud: &Cloud, server: &Server, name: &str) -> PathBuf {
    let bare = cloud.world.dir.path().join("remote.git");
    let clone = cloud.data(name).join("workspaces/ana/r1");
    let application = cloud.world.store().applications().expect("applications").remove(0);
    let there = server.kernel.repository_folder(&application, "r1").await.expect("brought").expect("a folder");
    assert_eq!(there, clone);
    assert!(bare.is_dir());
    clone
}

fn conversation(cloud: &Cloud, clone: &Path, name: &str, folder: &str) -> PathBuf {
    crate::git::worktree(Some(clone), &cloud.data(name), &format!("terminal/{folder}"), None, folder, "ana").expect("worktree")
}

async fn a_conversation_on_an_application_goes_on_dirty_and_clean_in_a_server_with_an_empty_disk(cloud: &Cloud) {
    bound(cloud);
    let a = cloud.server("a").await;
    let clone = cloned(cloud, &a, "a").await;
    let (dirty, clean) = (conversation(cloud, &clone, "a", "terminal-c1-0"), conversation(cloud, &clone, "a", "terminal-c2-0"));
    let stays = [a.kernel.stay(&dirty, "ana").await.expect("dirty"), a.kernel.stay(&clean, "ana").await.expect("clean")];
    write(&dirty, "draft.txt", "draft");
    write(&clean, "done.txt", "done");
    git(&clean, &["add", "-A"]);
    git(&clean, &["commit", "-qm", "pushed"]);
    git(&clean, &["push", "-q", "-u", "origin", "terminal/terminal-c2-0"]);
    drop(stays);
    let_go(&a, "worktrees/terminal-c1-0").await;
    let_go(&a, "worktrees/terminal-c2-0").await;
    let row = cloud.world.store().work_place("worktrees/terminal-c1-0").expect("row").expect("kept");
    assert_eq!(row.work.repository.map(|kept| (kept.id, kept.owner)), Some(("r1".to_owned(), "ana".to_owned())));
    std::fs::rename(cloud.data("a"), cloud.world.dir.path().join("gone")).expect("the disk is gone");
    let b = cloud.server("b").await;
    let (dirty, clean) = (cloud.data("b").join("worktrees/terminal-c1-0"), cloud.data("b").join("worktrees/terminal-c2-0"));
    let stays = [b.kernel.stay(&dirty, "ana").await.expect("dirty"), b.kernel.stay(&clean, "ana").await.expect("clean")];
    assert_eq!(read(&dirty, "draft.txt").as_deref(), Some("draft"));
    assert_eq!(git(&clean, &["log", "-1", "--format=%s"]), "pushed");
    assert_eq!(git(&clean, &["branch", "--show-current"]), "terminal/terminal-c2-0");
    assert!(cloud.data("b").join("workspaces/ana/r1").is_dir());
    drop(stays);
    let_go(&b, "worktrees/terminal-c1-0").await;
    let_go(&b, "worktrees/terminal-c2-0").await;
}

async fn a_conversation_kept_before_its_repository_was_recorded_is_brought_too(cloud: &Cloud) {
    bound(cloud);
    let a = cloud.server("a").await;
    let clone = cloned(cloud, &a, "a").await;
    let folder = conversation(cloud, &clone, "a", "terminal-c1-0");
    let stay = a.kernel.stay(&folder, "ana").await.expect("entered");
    write(&folder, "draft.txt", "draft");
    drop(stay);
    let_go(&a, "worktrees/terminal-c1-0").await;
    let store = cloud.world.store();
    let forgotten = |place: &str| {
        let mut work = store.work_place(place).expect("row").expect("kept").work;
        work.repository = None;
        let data = serde_json::to_string(&work).expect("json");
        let sql = "UPDATE work_places SET data = ?2 WHERE place = ?1";
        store.database().write(|conn| conn.execute(sql, database::args![place, data])).expect("as it was")
    };
    forgotten("worktrees/terminal-c1-0");
    let b = cloud.server("b").await;
    let stay = b.kernel.stay(&cloud.data("b").join("worktrees/terminal-c1-0"), "ana").await.expect("brought");
    assert_eq!(read(&cloud.data("b").join("worktrees/terminal-c1-0"), "draft.txt").as_deref(), Some("draft"));
    drop(stay);
    let_go(&b, "worktrees/terminal-c1-0").await;
    forgotten("worktrees/terminal-c1-0");
    crash(b.kernel).await;
    let _b = cloud.server("b").await;
    soon(|| store.work_place("worktrees/terminal-c1-0").ok().flatten()?.work.repository).await;
}

async fn a_conversation_on_a_project_without_a_remote_goes_on_in_another_server(cloud: &Cloud) {
    let project = cloud.data("a").join("workspaces/ana/r1");
    std::fs::create_dir_all(&project).expect("dir");
    git(&project, &["init", "-q", "-b", "main"]);
    write(&project, "a.txt", "one\n");
    git(&project, &["add", "-A"]);
    git(&project, &["commit", "-qm", "only here"]);
    application(cloud, &project, "");
    let a = cloud.server("a").await;
    let folder = conversation(cloud, &project, "a", "terminal-c1-0");
    let stay = a.kernel.stay(&folder, "ana").await.expect("entered");
    write(&folder, "draft.txt", "draft");
    drop(stay);
    let_go(&a, "worktrees/terminal-c1-0").await;
    std::fs::rename(cloud.data("a"), cloud.world.dir.path().join("gone")).expect("the disk is gone");
    let b = cloud.server("b").await;
    let there = cloud.data("b").join("worktrees/terminal-c1-0");
    let stay = b.kernel.stay(&there, "ana").await.expect("brought");
    assert_eq!(read(&there, "draft.txt").as_deref(), Some("draft"));
    assert_eq!(git(&there, &["log", "-1", "--format=%s", "main"]), "only here");
    drop(stay);
    let_go(&b, "worktrees/terminal-c1-0").await;
}

const PROJECT: &str = "workspaces/ana/r1";

async fn a_branch_made_in_the_repository_itself_goes_to_another_server(cloud: &Cloud) {
    bound(cloud);
    let (a, b, c) = (cloud.server("a").await, cloud.server("b").await, cloud.server("c").await);
    let (on_a, on_b) = (cloned(cloud, &a, "a").await, cloned(cloud, &b, "b").await);
    let stay = a.kernel.stay(&on_a, "ana").await.expect("entered");
    git(&on_a, &["checkout", "-q", "-b", "feat"]);
    write(&on_a, "feat.txt", "feat");
    git(&on_a, &["add", "-A"]);
    git(&on_a, &["commit", "-qm", "on feat"]);
    git(&on_a, &["push", "-q", "-u", "origin", "feat"]);
    drop(stay);
    let_go(&a, PROJECT).await;
    let stay = b.kernel.stay(&on_b, "ana").await.expect("with a clone");
    assert_eq!(git(&on_b, &["branch", "--show-current"]), "feat");
    assert_eq!(git(&on_b, &["log", "-1", "--format=%s"]), "on feat");
    assert!(on_b.join("feat.txt").exists());
    drop(stay);
    let_go(&b, PROJECT).await;
    let on_c = cloud.data("c").join(PROJECT);
    let stay = c.kernel.stay(&on_c, "ana").await.expect("without a clone");
    assert_eq!(git(&on_c, &["branch", "--show-current"]), "feat");
    assert!(on_c.join("feat.txt").exists());
    drop(stay);
    let_go(&c, PROJECT).await;
}

async fn what_is_dirty_in_an_older_clean_clone_is_set_aside_first(cloud: &Cloud) {
    bound(cloud);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let (on_a, on_b) = (cloned(cloud, &a, "a").await, cloned(cloud, &b, "b").await);
    drop(a.kernel.stay(&on_a, "ana").await.expect("entered"));
    let_go(&a, PROJECT).await;
    write(&on_a, "stale.txt", "stale");
    let stay = b.kernel.stay(&on_b, "ana").await.expect("entered");
    write(&on_b, "fresh.txt", "fresh");
    git(&on_b, &["add", "-A"]);
    git(&on_b, &["commit", "-qm", "fresh"]);
    git(&on_b, &["push", "-q", "origin", "main"]);
    drop(stay);
    let_go(&b, PROJECT).await;
    let stay = a.kernel.stay(&on_a, "ana").await.expect("again");
    assert!(on_a.join("fresh.txt").exists() && !on_a.join("stale.txt").exists());
    let held = cloud.storage.as_ref().expect("storage").keys();
    assert_eq!(held.iter().filter(|key| key.contains("superseded-")).count(), 1, "{held:?}");
    drop(stay);
    let_go(&a, PROJECT).await;
}

async fn work_that_could_not_be_saved_waits_for_its_server_and_goes_on_when_it_is_gone(cloud: &Cloud) {
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let input = bound(cloud);
    let doomed = cloud.doomed("a");
    let id = doomed.create("agent", input);
    let tree = working(&doomed.server).await;
    write(&tree, "early.txt", "early");
    let place = names::named(&cloud.data("a"), &tree).expect("a place");
    places::save_now(&doomed.server.kernel.shared, &place).await;
    let store = cloud.world.store();
    let first = store.work_place(&place).expect("row").expect("kept");
    assert_eq!((first.number, first.work.saved_at.is_some()), (1, true));
    write(&tree, "later.txt", "later");
    let storage = cloud.storage.as_ref().expect("storage");
    storage.refuse(&[500; 60]);
    places::save_now(&doomed.server.kernel.shared, &place).await;
    storage.refuse(&[]);
    assert!(store.work_place(&place).expect("row").expect("kept").work.unsaved.is_some());
    let _dead = doomed.die();
    let b = cloud.server("b").await;
    ended(&b.kernel, &id).await;
    let request = b.engine.requests()[0].clone();
    let there = request.session.cwd.clone();
    assert_eq!(read(&there, "early.txt").as_deref(), Some("early"));
    assert_eq!(read(&there, "later.txt"), None);
    let told = request.session.append_system.unwrap_or_default();
    let at = crate::texts::moment(first.work.saved_at.expect("saved"));
    assert!(told.contains(crate::texts::LOST) && told.contains(&at), "{told}");
    let shown = request.prompt.shown.map(|shown| shown.text).unwrap_or_default();
    assert!(shown.contains("pode ter se perdido") && shown.contains(&at), "{shown}");
    let row = store.work_place(&place).expect("row").expect("kept");
    assert_eq!((row.work.lost, row.work.unsaved), (None, None), "it was told once");
}

async fn a_server_that_dies_before_the_first_save_is_never_silent(cloud: &Cloud) {
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
    let input = bound(cloud);
    let doomed = cloud.doomed("a");
    let id = doomed.create("agent", input);
    let tree = working(&doomed.server).await;
    write(&tree, "early.txt", "early");
    let _dead = doomed.die();
    let b = cloud.server("b").await;
    ended(&b.kernel, &id).await;
    let request = b.engine.requests()[0].clone();
    assert!(!request.session.cwd.join("early.txt").exists());
    let told = request.session.append_system.unwrap_or_default();
    assert!(told.contains(crate::texts::LOST) && told.contains("never saved"), "{told}");
    let shown = request.prompt.shown.map(|shown| shown.text).unwrap_or_default();
    assert!(shown.contains("nunca foi salvo"), "{shown}");
}

async fn a_folder_that_was_never_saved_starts_over_only_when_asked(cloud: &Cloud) {
    let doomed = cloud.doomed("a");
    let folder = cloud.data("a").join("worktrees/terminal-c1");
    std::fs::create_dir_all(&folder).expect("dir");
    let stay = tokio::task::block_in_place(|| doomed.stay(&folder)).expect("entered");
    write(&folder, "draft.txt", "draft");
    let _dead = doomed.die();
    tokio::time::sleep(SOON).await;
    drop(stay);
    cloud.lapse("place/worktrees/terminal-c1");
    let b = cloud.server("b").await;
    let there = cloud.data("b").join("worktrees/terminal-c1");
    let refused = b.kernel.stay(&there, "ana").await;
    let why = refused.expect_err("it says what happened");
    assert!(why.contains("nunca foi salva") && why.contains("tente de novo"), "{why}");
    assert!(!there.exists());
    let stay = b.kernel.stay(&there, "ana").await.expect("asked again").expect("managed");
    assert!(there.is_dir());
    let told = stay.told(&cloud.data("b")).unwrap_or_default();
    assert!(told.contains(crate::texts::LOST), "{told}");
    drop(stay);
    let_go(&b, "worktrees/terminal-c1").await;
}

async fn a_save_that_is_not_there_can_be_started_over(cloud: &Cloud) {
    let a = cloud.server("a").await;
    let id = waiting(cloud, &a).await;
    let spec = kept_by(&id, &a);
    let_go(&a, &spec.name).await;
    let store = cloud.world.store();
    let object = store.work_place(&spec.name).expect("row").expect("kept").work.object;
    crate::places::testing::forget_object(&a.kernel.shared, object.as_deref());
    let b = cloud.server("b").await;
    let of_b = kept_by(&id, &b);
    let refused = places::enter(&b.kernel.shared, of_b.clone()).await;
    let Err(crate::agent::Failure::Blocked(said)) = refused else { panic!("{refused:?}") };
    assert!(said.contains("tente de novo para recomeçar"), "{said}");
    let again = places::enter(&b.kernel.shared, of_b.clone()).await;
    assert!(again.is_err(), "trying by itself is not an answer");
    store.accept_work(&of_b.name, &said).expect("accepted");
    let entered = places::enter(&b.kernel.shared, of_b.clone()).await.expect("started over");
    assert!(of_b.path.join("a.txt").exists());
    assert!(entered.lost.is_some());
    entered.settle().await;
}

async fn the_first_save_comes_early(cloud: &Cloud) {
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.places.lock().expect("places").every = Some(Duration::from_secs(600));
    cloud.world.workflow("agent", &single("agent", AGENT));
    let input = bound(cloud);
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("agent", input).expect("item");
    let tree = working(&a).await;
    let place = names::named(&cloud.data("a"), &tree).expect("a place");
    let store = cloud.world.store();
    soon(|| store.work_place(&place).ok().flatten().filter(|row| row.number > 0)).await;
    a.kernel.cancel(&id).expect("cancelled");
    soon(|| (!a.kernel.shared.running(&id)).then_some(())).await;
}

async fn a_server_that_comes_back_saves_what_it_had(cloud: &Cloud) {
    cloud.places.lock().expect("places").every = Some(Duration::from_secs(600));
    let folder = cloud.data("a").join("worktrees/terminal-c1");
    std::fs::create_dir_all(&folder).expect("dir");
    let doomed = cloud.doomed("a");
    let stay = tokio::task::block_in_place(|| doomed.stay(&folder)).expect("entered");
    write(&folder, "draft.txt", "draft");
    let _dead = doomed.die();
    tokio::time::sleep(SOON).await;
    drop(stay);
    let store = cloud.world.store();
    assert!(store.work_place("worktrees/terminal-c1").expect("row").expect("kept").work.open);
    let back = cloud.server("a").await;
    soon(|| store.work_place("worktrees/terminal-c1").ok().flatten().filter(|row| row.number > 0 && !row.work.open)).await;
    let_go(&back, "worktrees/terminal-c1").await;
}

async fn an_item_that_cannot_be_read_has_not_ended(cloud: &Cloud) {
    cloud.places.lock().expect("places").keep = Duration::ZERO;
    let a = cloud.server("a").await;
    let id = waiting(cloud, &a).await;
    let spec = kept_by(&id, &a);
    let_go(&a, &spec.name).await;
    a.kernel.cancel(&id).expect("cancelled");
    soon(|| (!a.kernel.shared.running(&id)).then_some(())).await;
    let store = cloud.world.store();
    for sql in ["UPDATE items SET state = '{' WHERE id = ?1", "DELETE FROM snapshots WHERE item = ?1", "UPDATE work_events SET event = '{' WHERE item = ?1"] {
        store.database().write(|conn| conn.execute(sql, database::args![id.as_str()])).expect("broken");
    }
    assert!(store.item(&id).is_err(), "it cannot be read");
    tokio::time::sleep(Duration::from_millis(20)).await;
    places::swept(&a.kernel.shared).await;
    assert_eq!(store.work_places_of(id.as_str()).expect("rows").len(), 1);
    a.kernel.shutdown();
}

async fn what_was_overtaken_is_set_aside_a_few_times_only(cloud: &Cloud) {
    let a = cloud.server("a").await;
    let folder = cloud.data("a").join("worktrees/terminal-c1");
    for round in 0..5 {
        write(&folder, "stale.txt", &format!("stale {round}"));
        places::testing::overtaken(&a.kernel.shared, "worktrees/terminal-c1", &folder);
        places::testing::overtaken(&a.kernel.shared, "worktrees/terminal-c1", &folder);
    }
    let held = cloud.storage.as_ref().expect("storage").keys();
    assert_eq!(held.iter().filter(|key| key.contains("superseded-")).count(), 3, "{held:?}");
}

async fn a_rewind_asked_twice_keeps_the_second(cloud: &Cloud) {
    let a = cloud.server("a").await;
    let id = waiting(cloud, &a).await;
    let spec = kept_by(&id, &a);
    let store = cloud.world.store();
    store.ask_reset(&spec.name, "first").expect("asked");
    store.ask_reset(&spec.name, "second").expect("asked again");
    store.reset_done(&spec.name, "first").expect("the first one ended");
    let row = store.work_place(&spec.name).expect("row").expect("kept");
    assert_eq!(row.work.reset.as_deref(), Some("second"));
}

fn refusing(cloud: &Cloud, table: &str, condition: &str) -> String {
    let store = cloud.world.store();
    let (make, undo) = if store.database().shared() {
        (
            format!("ALTER TABLE {table} ADD CONSTRAINT refusing CHECK (NOT ({})) NOT VALID", condition.replace("NEW.", "")),
            format!("ALTER TABLE {table} DROP CONSTRAINT refusing"),
        )
    } else {
        (
            format!("CREATE TRIGGER refusing BEFORE UPDATE ON {table} WHEN {condition} BEGIN SELECT RAISE(ABORT, 'refused'); END"),
            "DROP TRIGGER refusing".to_owned(),
        )
    };
    store.database().write(|conn| conn.batch(&make)).expect("refusing");
    undo
}

async fn a_save_whose_commit_is_unknown_keeps_what_it_sent(cloud: &Cloud) {
    let a = cloud.server("a").await;
    let id = waiting(cloud, &a).await;
    let spec = kept_by(&id, &a);
    let entered = places::enter(&a.kernel.shared, spec.clone()).await.expect("entered");
    let number = cloud.world.store().work_place(&spec.name).expect("row").expect("kept").number;
    write(&spec.path, "new.txt", "new");
    let undo = refusing(cloud, "work_places", &format!("NEW.number > {number}"));
    assert!(entered.settle().await.is_some());
    cloud.world.store().database().write(|conn| conn.batch(&undo)).expect("again");
    let held = cloud.storage.as_ref().expect("storage").keys();
    assert!(held.iter().any(|key| key.contains(&format!("/{}-", number + 1))), "{held:?}");
}

async fn a_folder_that_breaks_while_it_opens_is_let_go(cloud: &Cloud) {
    let a = cloud.server("a").await;
    let id = waiting(cloud, &a).await;
    let spec = kept_by(&id, &a);
    let_go(&a, &spec.name).await;
    assert!(places::claims::testing::broke_while_opening(&a.kernel.shared, &spec).await);
    assert!(!a.kernel.shared.places.holds(&spec.name));
    let name = format!("place/{}", spec.name);
    assert!(!cloud.world.store().live_claims("place/").expect("claims").contains(&name));
}

async fn a_claim_that_cannot_be_renewed_is_lost_before_it_lapses(cloud: &Cloud) {
    let a = cloud.server("a").await;
    let id = waiting(cloud, &a).await;
    let spec = kept_by(&id, &a);
    let entered = places::enter(&a.kernel.shared, spec.clone()).await.expect("entered");
    assert!(a.kernel.shared.places.holds(&spec.name));
    let undo = refusing(cloud, "claims", "NEW.name LIKE 'place/%'");
    soon(|| (!a.kernel.shared.places.holds(&spec.name)).then_some(())).await;
    let name = format!("place/{}", spec.name);
    let store = cloud.world.store();
    assert!(store.live_claims("place/").expect("claims").contains(&name), "before it lapses");
    store.database().write(|conn| conn.batch(&undo)).expect("again");
    entered.settle().await;
}

async fn a_folder_another_server_of_the_same_disk_works_in_is_not_removed(cloud: &Cloud) {
    let a = cloud.server("a").await;
    let id = waiting(cloud, &a).await;
    let spec = kept_by(&id, &a);
    let_go(&a, &spec.name).await;
    let store = cloud.world.store();
    let other = store.take_claim(&format!("place/{}", spec.name), "other", 60_000).expect("claim").expect("taken");
    let only = std::collections::BTreeSet::from([spec.name.clone()]);
    places::let_go(&a.kernel.shared, &only);
    assert!(spec.path.exists(), "another server works in it");
    store.release_claim(&other).expect("released");
    places::let_go(&a.kernel.shared, &only);
    assert!(!spec.path.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_alone_keeps_no_rows_and_no_saves() {
    let mut world = World::new();
    world.init_git();
    world.workflow("agent", &single("agent", AGENT));
    let kernel = world.start().await;
    let id = kernel.create_item("agent", json!({ "title": "t" })).expect("item");
    ended(&kernel, &id).await;
    assert!(world.store().work_places().expect("rows").is_empty());
    for left in ["places", "saving", "work-saves"] {
        assert!(!world.dir.path().join("data").join(left).exists(), "{left}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_repository_folder_stops_the_step_on_a_server_alone_too() {
    let world = World::new();
    world.workflow("agent", &single("agent", AGENT));
    let kernel = world.start().await;
    let missing = world.dir.path().join("not/here");
    let application = json!({ "id": "app", "name": "Loja", "repositories": [{ "id": "r1", "directory": missing.to_string_lossy() }] });
    let id = kernel.create_item("agent", json!({ "title": "t", "application": application })).expect("item");
    let item = until(&kernel, &id, |item| item.is_ended() || item.impediment.is_some()).await;
    assert!(serde_json::to_string(&item).expect("json").contains("não tem pasta nesta máquina"));
    assert_eq!(world.engine.runs(), 0);
}

async fn a_conversation_in_another_server_still_has_the_other_repositories(cloud: &Cloud) {
    let input = bound(cloud);
    let store = cloud.world.store();
    let mut application = store.applications().expect("applications").remove(0);
    let mut second = application.repositories[0].clone();
    second.id = "r2".into();
    second.directory = "/nowhere/one/workspaces/ana/r2".into();
    let mut third = second.clone();
    third.id = "r3".into();
    third.directory = "/nowhere/one/workspaces/ana/r3".into();
    third.read_only = true;
    application.repositories.extend([second, third]);
    let bare = cloud.world.dir.path().join("remote.git").to_string_lossy().into_owned();
    for id in ["r2", "r3"] {
        let source = RepositorySource { owner: "ana".into(), id: id.into(), remote: bare.clone(), resources: false };
        store.keep_repository_source(&source).expect("source");
    }
    store.save_application(&application).expect("application");
    cloud.world.workflow("agent", &single("agent", "await ctx.agent(\"worker\", \"veja\", { inPlace: true }); return ctx.pass({});"));
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("agent", input).expect("item");
    ended(&a.kernel, &id).await;
    let item = store.item(&id).expect("read").expect("item");
    drop(a);
    std::fs::rename(cloud.data("a"), cloud.world.dir.path().join("gone")).expect("the disk is gone");
    let b = cloud.server("b").await;
    let folder = cloud.data("a").join("workspaces/ana/r1");
    let around = b.kernel.around(&item, &folder).await.expect("entered");
    assert_eq!(around.write, [cloud.data("b").join("workspaces/ana/r2")]);
    assert_eq!(around.read, [cloud.data("b").join("workspaces/ana/r3")]);
    assert!(around.write.iter().chain(&around.read).all(|folder| folder.join(".git").exists()));
    assert!(b.kernel.shared.places.holds("workspaces/ana/r2"), "held while the conversation works");
    drop(around);
    soon(|| (!b.kernel.shared.places.holds("workspaces/ana/r2")).then_some(())).await;
}

async fn a_conversation_in_a_group_brings_the_repositories_of_every_application_of_that_group(cloud: &Cloud) {
    let store = cloud.world.store();
    let bare = remote(cloud).to_string_lossy().into_owned();
    for id in ["one", "two"] {
        let repository = Repository { id: format!("r-{id}"), ..Repository::default() };
        let application =
            Application { id: id.into(), name: id.into(), repositories: vec![repository], ..Application::default() };
        store.save_application(&application).expect("application");
        store.set_owner(store::ownership::APPLICATION, id, "group:shop").expect("owner");
        let source = RepositorySource { owner: "group:shop".into(), id: format!("r-{id}"), remote: bare.clone(), resources: false };
        store.keep_repository_source(&source).expect("source");
    }
    cloud.world.workflow("agent", &single("agent", "await ctx.agent(\"worker\", \"veja\", { inPlace: true }); return ctx.pass({});"));
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("agent", json!({ "title": "t", "owner": "ana", "inGroup": "group:shop" })).expect("item");
    ended(&a.kernel, &id).await;
    let session = a.engine.requests().last().expect("ran").session.clone();
    assert_eq!(session.cwd, cloud.data("a").join("workspaces/group:shop/r-one"));
    assert_eq!(session.add_dirs, [cloud.data("a").join("workspaces/group:shop/r-two")]);
}
