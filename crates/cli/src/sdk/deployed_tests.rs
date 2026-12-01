use std::process::Command;

use objects::Objects;

use super::*;

fn git(folder: &Path, args: &[&str]) {
    let named = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
    let ran = Command::new("git").current_dir(folder).args(named).args(args).output().expect("git");
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
}

fn committed(repo: &Path, text: &str) {
    std::fs::create_dir_all(repo.join("content/agents")).expect("folder");
    std::fs::write(repo.join("content/agents/a.ts"), text).expect("text");
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", text]);
}

#[test]
fn a_deployment_installs_updates_goes_back_and_uninstalls_for_every_server() {
    let repo = tempfile::tempdir().expect("repo");
    git(repo.path(), &["init", "-q", "-b", "main"]);
    committed(repo.path(), "one");
    let data = tempfile::tempdir().expect("data");
    let kept = Kept::on(Objects::folder(data.path()));
    let told = || Ok(());
    let sdk = Deployed::on(&kept, &told);
    let source = format!("file://{}", repo.path().display());
    let wanted = Wanted { source, reference: String::new(), name: Some("flow".into()), path: "content".into() };
    assert!(sdk.install(&wanted).expect("installed").starts_with("flow installed at"));
    assert!(sdk.install(&wanted).is_err_and(|why| why.contains("already installed")));
    let folder = Wanted { source: repo.path().display().to_string(), ..wanted.clone() };
    assert!(sdk.install(&folder).is_err_and(|why| why.contains("give a Git URL")));
    let empty = Wanted { name: Some("none".into()), path: String::new(), ..wanted };
    assert!(sdk.install(&empty).is_err_and(|why| why.contains("holds no agents")));
    assert!(sdk.list().expect("list").contains("flow"));
    assert!(sdk.update(None).expect("updated").contains("up to date"));
    committed(repo.path(), "two");
    assert!(sdk.update(Some("flow")).expect("updated").contains("updated to"));
    assert!(sdk.update(Some("none")).is_err());

    let server = tempfile::tempdir().expect("server");
    let packages = packages::Packages::new(kept.clone(), server.path());
    let text = || std::fs::read_to_string(server.path().join("links/flow/agents/a.ts")).ok();
    packages.sync().expect("synced");
    assert_eq!(text().as_deref(), Some("two"));
    sdk.back(None).expect("back");
    packages.sync().expect("synced");
    assert_eq!(text().as_deref(), Some("one"));
    sdk.uninstall("flow").expect("uninstalled");
    packages.sync().expect("synced");
    assert_eq!(text(), None);
    assert!(sdk.uninstall("flow").is_err());
}

#[test]
fn what_comes_with_the_deployment_is_neither_updated_nor_uninstalled_here() {
    let data = tempfile::tempdir().expect("data");
    let kept = Kept::on(Objects::folder(data.path()));
    let package = Package { name: "cloud".into(), sha256: "a".repeat(64), bundled: true, ..Package::default() };
    kept.change(&mut |now| Ok(Some(now.with(package.clone())))).expect("listed");
    let told = || Err("the database does not answer".to_owned());
    let sdk = Deployed::on(&kept, &told);
    assert!(sdk.update(None).expect("told").contains("comes with the deployment"));
    assert!(sdk.uninstall("cloud").is_err_and(|why| why.contains("comes with the deployment")));
}
