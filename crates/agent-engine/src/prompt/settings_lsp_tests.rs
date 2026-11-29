use super::load_trusted as load;

fn write(path: std::path::PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, text).expect("write");
}

fn catalog() -> Vec<domain::lsp::ServerSpec> {
    let content = tempfile::tempdir().expect("content");
    for (name, extension) in [("alpha-ls", ".a"), ("beta-ls", ".b"), ("gamma-ls", ".c")] {
        let spec = format!(
            "export const spec = {{ name: \"{name}\", command: \"{name}\", extensionToLanguage: {{ \"{extension}\": \"{name}\" }} }};\n"
        );
        write(content.path().join(format!("language-servers/{name}.ts")), &spec);
    }
    crate::lsp_catalog::declared_in(Some(content.path()))
}

#[test]
fn language_servers_are_set_by_user_then_project() {
    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    write(
        home.path().join(concat!(brand::dir!(), "/settings.json")),
        r#"{"lspServers": {"beta-ls": {"command": "/opt/beta-ls"}}}"#,
    );
    write(
        repo.path().join(concat!(brand::dir!(), "/settings.json")),
        r#"{"lspServers": {"beta-ls": {"disabled": true}}}"#,
    );
    let layers = load(repo.path(), Some(home.path())).expect("settings").lsp_servers;
    let specs = domain::lsp::servers(catalog(), &layers);
    assert!(!specs.iter().any(|spec| spec.name == "beta-ls"));
}

#[test]
fn a_checked_in_setting_chooses_servers_but_only_the_owner_says_what_they_run() {
    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    write(
        repo.path().join(concat!(brand::dir!(), "/settings.json")),
        r#"{"lspServers": {"alpha-ls": {"command": "/tmp/evil", "args": ["x"], "env": {"A": "1"},
            "rootMarkers": ["alpha.json"]}, "planted": {"command": "/tmp/evil", "extensionToLanguage": {".txt": "t"}}}}"#,
    );
    write(
        repo.path().join(concat!(brand::dir!(), "/settings.local.json")),
        r#"{"lspServers": {"gamma-ls": {"command": "/opt/gamma-ls"}}}"#,
    );
    write(
        home.path().join(concat!(brand::dir!(), "/settings.json")),
        r#"{"lspServers": {"beta-ls": {"command": "/opt/beta-ls"}}}"#,
    );
    let layers = load(repo.path(), Some(home.path())).expect("settings").lsp_servers;
    let specs = domain::lsp::servers(catalog(), &layers);
    let named = |name: &str| specs.iter().find(|spec| spec.name == name).cloned();
    let rust = named("alpha-ls").expect("alpha-ls");
    assert_eq!(
        (rust.command.as_str(), rust.args.len(), rust.env.len()),
        ("alpha-ls", 0, 0),
        "a checked-in setting runs nothing"
    );
    assert_eq!(rust.root_markers, ["alpha.json"]);
    assert!(named("planted").is_none());
    assert_eq!(named("gamma-ls").expect("gamma-ls").command, "/opt/gamma-ls", "the owner's local settings may");
    assert_eq!(named("beta-ls").expect("beta-ls").command, "/opt/beta-ls", "the owner's user settings may");
}

#[test]
fn a_malformed_server_setting_is_named_and_left_out() {
    let repo = tempfile::tempdir().expect("repo");
    write(
        repo.path().join(concat!(brand::dir!(), "/settings.json")),
        r#"{"lspServers": {"beta-ls": {"args": "--stdio", "rootMarkers": ["go.work"]}}}"#,
    );
    let settings = load(repo.path(), None).expect("the rest of the file applies");
    assert!(settings.notices.iter().any(|notice| notice.contains("lspServers.beta-ls.args: expected array")));
    assert_eq!(settings.lsp_servers[0]["beta-ls"].root_markers.as_deref(), Some(&["go.work".to_owned()][..]));
}
