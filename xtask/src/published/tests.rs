use std::path::PathBuf;

use super::*;

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

fn moved(from: &str, to: &str) -> Retired {
    Retired { from: from.to_owned(), to: Successor::By(to.to_owned()) }
}

fn checked(current: &[&str], ledger: &[&str], before: &[&str], gone: &[Retired]) -> Vec<String> {
    let (current, ledger, before) = (set(current), set(ledger), set(before));
    check(&Ledgers { path: LEDGER, retired_at: RETIRED, current: &current, ledger: &ledger, before: &before, retired: gone })
}

#[test]
fn removing_a_published_id_fails() {
    let found = checked(&["action:x/a.get"], &["action:x/a.get", "action:x/a.old"], &[], &[]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("published-id action:x/a.old: removed without retirement"), "{found:?}");
}

#[test]
fn adding_then_migrating_then_retiring_passes() {
    let new = checked(&["action:x/a.old", "action:x/a.new"], &["action:x/a.old"], &["action:x/a.old"], &[]);
    assert_eq!(new, ["published-id action:x/a.new: new id, add it with `xtask conformance --publish`"]);
    let both = ["action:x/a.old", "action:x/a.new"];
    assert_eq!(checked(&both, &both, &["action:x/a.old"], &[]), Vec::<String>::new());
    let retired = [moved("action:x/a.old", "action:x/a.new")];
    assert_eq!(checked(&["action:x/a.new"], &both, &both, &retired), Vec::<String>::new());
}

#[test]
fn a_retired_id_cannot_come_back_nor_point_to_nothing() {
    let retired = [moved("route:/b", "route:/a")];
    let found = checked(&["route:/a", "route:/b"], &["route:/a", "route:/b"], &[], &retired);
    assert_eq!(found, ["published-id route:/b: retired, so it cannot be published again"]);
    let found = checked(&["route:/a"], &["route:/a", "route:/b"], &[], &[moved("route:/b", "route:/c")]);
    assert_eq!(found, ["published-id route:/b: retired in favor of route:/c, which is not published"]);
    let removed = [Retired { from: "route:/b".into(), to: Successor::Removed { reason: "gone".into() } }];
    assert_eq!(checked(&["route:/a"], &["route:/a", "route:/b"], &[], &removed), Vec::<String>::new());
}

#[test]
fn an_id_cannot_leave_the_ledger_even_when_retired() {
    let retired = [moved("route:/b", "route:/a")];
    let found = checked(&["route:/a"], &["route:/a"], &["route:/a", "route:/b"], &retired);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("published-id route:/b: left content/published.json"), "{found:?}");
}

#[test]
fn the_tables_read_the_ids_and_refuse_malformed_entries() {
    assert_eq!(ids_of(&ledger_text(&set(&["b", "a"]), None)), Ok(set(&["a", "b"])));
    assert!(ids_of("{ \"ids\": [\"a\", 3] }").is_err());
    assert!(ids_of("{ \"schema_version\": 1 }").is_err());
    let table = r#"{ "imports": [], "ids": [{ "from": "route:/old", "to": "route:/new" }, { "from": "route:/gone", "to": null, "reason": "no one calls it" }] }"#;
    let removed = Retired { from: "route:/gone".into(), to: Successor::Removed { reason: "no one calls it".into() } };
    assert_eq!(retired_of(table), Ok(vec![moved("route:/old", "route:/new"), removed]));
    assert_eq!(retired_of("{ \"imports\": [] }"), Ok(Vec::new()));
    for broken in [
        r#"{ "ids": [{ "from": "route:/gone" }] }"#,
        r#"{ "ids": [{ "from": "route:/gone", "to": null }] }"#,
        r#"{ "ids": [{ "to": "route:/new" }] }"#,
        r#"{ "ids": [{ "from": "route:/gone", "to": 3 }] }"#,
        r#"{ "ids": {} }"#,
    ] {
        assert!(retired_of(broken).is_err(), "{broken}");
    }
}

#[test]
fn every_shipped_server_route_is_in_the_ledger() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let ledger = ids_of(&std::fs::read_to_string(root.join(LEDGER)).expect("ledger")).expect("ids");
    let routes = crate::routes::routes(&root).expect("routes");
    let missing: Vec<&String> = routes.difference(&ledger).collect();
    assert!(missing.is_empty(), "{missing:?}");
    let retired = retired_of(&std::fs::read_to_string(root.join(RETIRED)).expect("retired")).expect("retired ids");
    assert!(retired.iter().all(|entry| !routes.contains(&entry.from)), "{retired:?}");
}

fn repo() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("root");
    write(root.path(), LEDGER, &ledger_text(&set(&["route:/a"]), None));
    write(root.path(), RETIRED, "{}");
    write(root.path(), "content/connectors/x/published.json", &ledger_text(&set(&["connector:x", "action:x/a.old"]), None));
    git(root.path(), &["init", "-q"]);
    git(root.path(), &["add", "."]);
    git(root.path(), &["-c", "user.email=x@y", "-c", "user.name=x", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "c"]);
    root
}

fn write(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
    std::fs::write(file, text).expect("write");
}

fn git(root: &Path, args: &[&str]) {
    let ran = std::process::Command::new("git").current_dir(root).args(args).output().expect("git");
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
}

fn found(root: &Path, plugins: &[(&str, &[&str])]) -> Vec<String> {
    let plugins = plugins.iter().map(|(folder, ids)| ((*folder).to_owned(), set(ids))).collect();
    findings(root, &set(&["route:/a"]), &plugins).expect("findings")
}

#[test]
fn a_plugin_s_ids_live_beside_it_and_leave_with_its_folder() {
    let root = repo();
    let path = "content/connectors/x/published.json";
    let both = [("x", &["connector:x", "action:x/a.old"][..])];
    assert_eq!(found(root.path(), &both), Vec::<String>::new());
    let dropped = found(root.path(), &[("x", &["connector:x"])]);
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert!(dropped[0].contains("action:x/a.old: removed without retirement") && dropped[0].contains(path), "{dropped:?}");
    let retired = json!([{ "from": "action:x/a.old", "to": null, "reason": "gone" }]);
    write(root.path(), path, &ledger_text(&set(&["connector:x", "action:x/a.old"]), Some(&retired)));
    assert_eq!(found(root.path(), &[("x", &["connector:x"])]), Vec::<String>::new());
    write(root.path(), path, &ledger_text(&set(&["connector:x"]), None));
    let left = found(root.path(), &[("x", &["connector:x"])]);
    assert!(left.len() == 1 && left[0].contains("left content/connectors/x/published.json"), "{left:?}");
    std::fs::remove_file(root.path().join(path)).expect("removed");
    let lost = found(root.path(), &both);
    assert!(lost.iter().any(|finding| finding.contains("left content/connectors/x/published.json")), "{lost:?}");
    std::fs::remove_dir_all(root.path().join("content/connectors/x")).expect("the whole plugin");
    assert_eq!(found(root.path(), &[]), Vec::<String>::new());
}

#[test]
fn publishing_writes_each_ledger_beside_its_plugin_and_the_core_holds_only_its_own_ids() {
    let root = repo();
    write(root.path(), "content/connectors/y/index.ts", "");
    let plugins = Plugins::from([("y".to_owned(), set(&["connector:y"]))]);
    let added = publish(root.path(), &set(&["route:/a", "route:/b"]), &plugins).expect("published");
    assert_eq!(added.into_iter().collect::<Vec<_>>(), [("content/connectors/y/published.json".to_owned(), 1), (LEDGER.to_owned(), 1)]);
    write(root.path(), LEDGER, &ledger_text(&set(&["route:/a", "connector:y"]), None));
    let strange = found(root.path(), &[("y", &["connector:y"])]);
    assert_eq!(strange, ["published-id connector:y: removed without retirement; keep it, or retire it in content/retired.json (ids) after migrating", "published-id connector:y: belongs to the published.json beside its plugin, not to content/published.json"]);
}
