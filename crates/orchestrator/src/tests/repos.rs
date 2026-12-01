use serde_json::json;

use super::*;

const MULTI: &str = r#"
import { workflow } from "sdk";

export default workflow({
  name: "multi",
  async run(ctx, item) {
    const done = await ctx.agent("worker", "faça");
    const repos = item.application.repositories;
    const listed = await ctx.all(repos.map((repo) => (branch) => branch.exec("ls", { repository: repo.id })));
    return {
      changed: done.repositories.map((repo) => [repo.id, repo.changed]),
      ls: listed.map((ran) => ran.stdout.trim()),
    };
  },
});
"#;

fn git_repo(path: &Path, file: &str) {
    std::fs::create_dir_all(path).expect("dir");
    std::fs::write(path.join(file), "oi").expect("write");
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec!["add", "-A"],
        vec!["commit", "-qm", "início"],
        vec!["branch", "develop"],
    ] {
        let done = platform::git::command(path).args(["-c", "user.email=a@b", "-c", "user.name=a"]).args(args).output();
        assert!(done.is_ok_and(|done| done.status.success()));
    }
}

fn application(first: &Path, second: &Path) -> Value {
    json!({
        "id": "app", "name": "Loja",
        "repositories": [
            { "id": "web", "directory": first.to_string_lossy(), "bindings": { "code": { "connection": "c1", "value": "acme/web" } },
              "run": "bun dev", "verify": ["bun test"] },
            { "id": "api", "directory": second.to_string_lossy(), "verify": ["cargo test"] },
        ],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_of_an_application_gets_a_worktree_per_repository_and_its_own_workflows() {
    crate::kinds::declared_for_tests();
    let mut world = World::new();
    world.init_git();
    let first = world.dir.path().join("web");
    let second = world.dir.path().join("api");
    git_repo(&second, "API.txt");
    let file = first.join(brand::DIR).join("workflows/multi.ts");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(&file, MULTI).expect("write");
    let agent = first.join(brand::DIR).join("agents/worker.md");
    std::fs::create_dir_all(agent.parent().expect("parent")).expect("dir");
    std::fs::write(&agent, WORKER).expect("write");
    git_repo(&first, "WEB.txt");
    *world.engine.state.write.lock().expect("lock") = Some("feito.txt".into());
    let kernel = world.start().await;

    assert!(kernel.create_item("multi", json!({ "title": "x" })).is_err());
    let input = json!({ "title": "x", "application": application(&first, &second) });
    let id = kernel.create_item("multi", input).expect("item");
    let item = ended(&kernel, &id).await;
    let done = output(&item);
    assert_eq!(done["changed"], json!([["web", true], ["api", false]]));
    let ls = done["ls"].as_array().expect("ls");
    assert!(ls[0].as_str().is_some_and(|text| text.contains("WEB.txt") && text.contains("feito.txt")), "{done}");
    assert!(ls[1].as_str().is_some_and(|text| text.contains("API.txt") && !text.contains("WEB.txt")), "{done}");

    let request = &world.engine.requests()[0];
    assert!(request.session.cwd.to_string_lossy().ends_with("--web"));
    assert_eq!(request.session.add_dirs.len(), 1);
    assert!(request.session.add_dirs[0].to_string_lossy().ends_with("--api"));
    let system = request.session.append_system.clone().unwrap_or_default();
    assert!(system.contains("`bun dev`") && system.contains("`cargo test`"), "{system}");
    drop(kernel);

    let again = world.start().await;
    let replayed = again.item(&id).expect("item").expect("kept");
    assert_eq!(output(&replayed), done);
}

const PLACED: &str = r#"
import { workflow } from "sdk";

export default workflow({
  name: "placed",
  async run(ctx, item) {
    const done = await ctx.agent("worker", "faça");
    const ran = await ctx.exec("ls", { repository: item.application.repositories[0].id });
    return { places: done.repositories, ls: ran.stdout.trim(), worktree: done.worktree };
  },
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_folder_is_worked_on_directly_without_git() {
    let world = World::new();
    let notes = world.dir.path().join("notas");
    let write = |name: &str, text: &str| {
        let file = notes.join(name);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, text).expect("write");
    };
    write("NOTAS.txt", "oi");
    write(&format!("{}/workflows/placed.ts", brand::DIR), PLACED);
    write(&format!("{}/agents/worker.md", brand::DIR), WORKER);
    *world.engine.state.write.lock().expect("lock") = Some("feito.txt".into());
    let kernel = world.start().await;

    let place = json!({ "id": "n", "directory": notes.to_string_lossy(), "kind": "folder" });
    let application = json!({ "id": "app", "name": "Notas", "repositories": [place] });
    let id = kernel.create_item("placed", json!({ "title": "x", "application": application })).expect("item");
    let item = ended(&kernel, &id).await;
    let done = output(&item);
    let path = notes.to_string_lossy();
    assert_eq!(done["places"], json!([{ "id": "n", "name": "notas", "worktree": path, "inPlace": true }]), "{done}");
    assert_eq!(done["worktree"], json!(path));
    assert!(done["ls"].as_str().is_some_and(|text| text.contains("NOTAS.txt") && text.contains("feito.txt")), "{done}");
    assert!(notes.join("feito.txt").exists(), "the agent wrote in the folder itself");
    assert!(!notes.join(".git").exists(), "the folder never becomes a git repository");
    assert_eq!(world.engine.requests()[0].session.cwd, notes);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_repository_is_consulted_in_a_detached_copy_the_agent_cannot_write() {
    let mut world = World::new();
    world.init_git();
    let first = world.dir.path().join("web");
    let second = world.dir.path().join("cfg");
    let file = second.join(brand::DIR).join("workflows/multi.ts");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(&file, MULTI).expect("write");
    let agent = second.join(brand::DIR).join("agents/worker.md");
    std::fs::create_dir_all(agent.parent().expect("parent")).expect("dir");
    std::fs::write(&agent, WORKER).expect("write");
    git_repo(&second, "CFG.txt");
    git_repo(&first, "WEB.txt");
    *world.engine.state.write.lock().expect("lock") = Some("feito.txt".into());
    world.engine.state.hold.store(true, Ordering::SeqCst);
    let kernel = world.start().await;

    let mut application = application(&first, &second);
    application["repositories"][1]["readOnly"] = json!(true);
    let repositories = application["repositories"].as_array_mut().expect("listed");
    repositories.reverse();
    let id = kernel.create_item("multi", json!({ "title": "x", "application": application })).expect("item");
    let request = eventually(|| world.engine.requests().into_iter().next()).await.expect("the agent started");
    consulted_while_the_agent_works(&request, &second);
    world.engine.state.hold.store(false, Ordering::SeqCst);
    let item = ended(&kernel, &id).await;
    let done = output(&item);
    assert_eq!(done["changed"], json!([["web", true], ["api", false]]));
    assert!(done["ls"][0].as_str().is_some_and(|text| text.contains("CFG.txt")), "{done}");
}

fn consulted_while_the_agent_works(request: &PromptRequest, second: &Path) {
    assert!(request.session.cwd.to_string_lossy().ends_with("--web"));
    assert!(request.session.add_dirs.is_empty(), "{:?}", request.session.add_dirs);
    let copy = request.session.read_dirs.first().expect("consulted").clone();
    assert!(copy.to_string_lossy().ends_with("--api") && copy != second, "{copy:?}");
    assert!(copy.join("CFG.txt").exists());
    let attached = platform::git::command(&copy).args(["symbolic-ref", "-q", "HEAD"]).output().expect("git");
    assert!(!attached.status.success(), "the copy is on no branch");
    let system = request.session.append_system.clone().unwrap_or_default();
    assert!(system.contains("Read only"), "{system}");
    let branches = platform::git::command(second).args(["branch", "--list"]).output().expect("git");
    assert_eq!(String::from_utf8_lossy(&branches.stdout).lines().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_items_in_different_directories_work_apart() {
    let mut world = World::new();
    world.init_git();
    world.workflow("plain", r#"import { workflow } from "sdk";
export default workflow({ name: "plain", async run(ctx) { const ran = await ctx.exec("ls"); return { ls: ran.stdout }; } });"#);
    let other = world.dir.path().join("other");
    let file = other.join(brand::DIR).join("workflows/plain.ts");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(&file, r#"import { workflow } from "sdk";
export default workflow({ name: "plain", async run(ctx) { const ran = await ctx.exec("ls"); return { ls: ran.stdout, other: true }; } });"#)
        .expect("write");
    git_repo(&other, "OTHER.txt");
    let kernel = world.start().await;
    let repo = world.repo();
    let own =
        json!({ "id": "h", "name": "Aqui", "repositories": [{ "id": "h", "directory": repo.to_string_lossy() }] });
    let here = kernel.create_item("plain", json!({ "title": "a", "application": own })).expect("item");
    let app =
        json!({ "id": "o", "name": "Outra", "repositories": [{ "id": "o", "directory": other.to_string_lossy() }] });
    let there = kernel.create_item("plain", json!({ "title": "b", "application": app })).expect("item");
    let here = output(&ended(&kernel, &here).await);
    let there = output(&ended(&kernel, &there).await);
    assert!(here["ls"].as_str().is_some_and(|text| text.contains("README")) && here["other"].is_null());
    assert!(there["ls"].as_str().is_some_and(|text| text.contains("OTHER.txt")) && there["other"] == true);
}

const ENVIRONMENT: &str = r#"
import { workflow } from "sdk";

export default workflow({
  name: "ambiente",
  async run(ctx) {
    await ctx.agent("worker", "faça");
    const ran = await ctx.exec("printf %s \"$APP_URL\"", { repository: "web" });
    return { url: ran.stdout };
  },
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_application_s_variables_reach_its_commands_and_agents_without_entering_the_item() {
    crate::kinds::declared_for_tests();
    let mut world = World::new();
    world.init_git();
    world.workflow("ambiente", ENVIRONMENT);
    let repository = store::Repository {
        id: "web".into(),
        directory: world.repo().to_string_lossy().into_owned(),
        fields: [("suite".to_owned(), serde_json::json!(["make suite"])), ("suiteFolder".to_owned(), serde_json::json!("suite"))].into(),
        ..store::Repository::default()
    };
    let application = store::Application {
        id: "app".into(),
        name: "Loja".into(),
        repositories: vec![repository],
        env: store::Environment::from([("APP_URL".to_owned(), "http://loja.local".to_owned())]),
        ..store::Application::default()
    };
    let snapshot = crate::provenance::snapshot(&world.store(), &application);
    world.store().save_application(&application).expect("app");
    let kernel = world.start().await;

    let id = kernel.create_item("ambiente", json!({ "title": "x", "application": snapshot })).expect("item");
    let item = ended(&kernel, &id).await;
    assert_eq!(output(&item)["url"], "http://loja.local");
    assert!(item.input["application"].get("env").is_none());
    let request = &world.engine.requests()[0];
    assert!(request.host.environment.contains(&("APP_URL".to_owned(), "http://loja.local".to_owned())));
    let system = request.session.append_system.clone().unwrap_or_default();
    assert!(system.contains("Full suite in `suite`: `make suite`"), "{system}");
}

fn opinion(output: &str) -> String {
    format!(
        "import {{ workflow, step }} from \"sdk\";\nconst write = step({{ name: \"write\", async run(ctx) {{ return ctx.pass({{ report: \"parecer.md\" }}); }} }});\nexport default workflow({{ name: \"opinion\", {output}steps: [write()] }});\n"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn the_output_of_an_item_comes_from_the_workflow_its_own_application_runs() {
    let mut world = World::new();
    world.init_git();
    world.workflow("opinion", &opinion(""));
    let other = world.dir.path().join("other");
    let file = other.join(brand::DIR).join("workflows/opinion.ts");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(&file, opinion("output: { kind: \"report\", audience: \"group:legal\" }, ")).expect("write");
    git_repo(&other, "OTHER.txt");
    let kernel = world.start().await;
    let app =
        json!({ "id": "o", "name": "Outra", "repositories": [{ "id": "o", "directory": other.to_string_lossy() }] });
    let there = kernel.create_item("opinion", json!({ "title": "b", "application": app })).expect("item");
    let here = kernel.create_item("opinion", json!({ "title": "a" })).expect("item");
    let there = ended(&kernel, &there).await;
    let here = ended(&kernel, &here).await;
    assert_eq!(kernel.output_of(&there).map(|output| output.kind), Some("report".to_owned()));
    assert_eq!(kernel.output_of(&here), None);
    assert!(matches!(there.ending, Some(domain::workflow::Ending::Finished { delivered: Some(_), .. })));
}

const FOLLOWED: &str = r#"
import { workflow } from "sdk";

export default workflow({
  name: "followed",
  async run(ctx, item) {
    await ctx.agent("worker", "faça", { worktree: item.branch ?? item.id });
    const again = await ctx.agent("worker", "continue", { worktree: item.branch ?? item.id });
    return { again: again.text };
  },
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn two_agents_that_ask_for_the_item_s_own_folder_work_in_the_same_one() {
    let mut world = World::new();
    world.init_git();
    world.write("workflows/followed.ts", FOLLOWED);
    world.write("agents/worker.md", WORKER);
    let kernel = world.start().await;
    let id = kernel.create_item("followed", json!({ "title": "Corrigir o login" })).expect("item");
    ended(&kernel, &id).await;
    let folders: Vec<_> = world.engine.requests().iter().map(|request| request.session.cwd.clone()).collect();
    assert_eq!(folders.len(), 2);
    assert_eq!(folders[0], folders[1]);
    assert!(!folders[0].to_string_lossy().contains(id.as_str()), "{folders:?}");
}

const PREPARED: &str = r#"
import { workflow } from "sdk";

export default workflow({
  name: "prepared",
  async run(ctx, item) {
    await ctx.exec("echo pronto > preparado.txt");
    await ctx.agent("worker", "faça", { worktree: item.branch ?? item.id });
    const listed = await ctx.exec("ls");
    return { listed: listed.stdout };
  },
});
"#;

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_works_where_the_command_before_it_did() {
    let mut world = World::new();
    world.init_git();
    world.write("workflows/prepared.ts", PREPARED);
    world.write("agents/worker.md", WORKER);
    *world.engine.state.write.lock().expect("lock") = Some("feito.txt".into());
    let kernel = world.start().await;
    let id = kernel.create_item("prepared", json!({ "title": "Corrigir o login" })).expect("item");
    let item = ended(&kernel, &id).await;
    let listed = output(&item)["listed"].to_string();
    assert!(listed.contains("preparado.txt") && listed.contains("feito.txt"), "{listed}");
}
