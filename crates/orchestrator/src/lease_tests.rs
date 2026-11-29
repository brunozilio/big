use super::*;

fn asking(lease: Value) -> Option<Asked> {
    asked(&lease)
}

#[test]
fn an_agent_asks_for_a_lease_by_capability_or_with_a_connection_and_environment() {
    let plain = asking(json!("vault")).expect("asked");
    assert_eq!(plain, Asked { capability: "vault".into(), connection: None, environment: None });
    let named = asking(json!({ "capability": "vault", "connection": "v-1", "environment": "prod" })).expect("asked");
    assert_eq!(named.connection.as_deref(), Some("v-1"));
    assert_eq!(named.environment.as_deref(), Some("prod"));
    assert!(asking(json!({ "connection": "v-1" })).is_none(), "a lease names its capability");
    assert!(asking(json!(true)).is_none());
    assert!(asking(json!("  ")).is_none());
    assert!(asking(Value::Null).is_none());
}

#[test]
fn the_binding_chosen_for_the_application_goes_to_the_lease_call() {
    let chosen = Binding::new("v-1", "team/reader");
    let asked = asking(json!("vault")).expect("asked");
    let (call, optional) = wanted(&asked, Some(&chosen));
    assert_eq!(call.connection.as_deref(), Some("v-1"));
    assert_eq!(call.action, "vault.lease");
    assert_eq!(call.capability, "vault");
    assert_eq!(call.args, json!({ "binding": "team/reader" }));
    assert!(optional, "an agent that only may use the lease still runs without it");
    let other = asking(json!({ "capability": "vault", "connection": "v-2", "environment": "hint" })).expect("asked");
    let (call, optional) = wanted(&other, Some(&chosen));
    assert_eq!((call.connection.as_deref(), call.args), (Some("v-2"), json!({ "environment": "hint" })));
    assert!(!optional);
}

#[test]
fn the_profiles_chosen_per_environment_go_with_the_environment_asked() {
    let mut chosen = Binding::new("v-1", "");
    let profile = |env: &str, slot: &str| {
        store::Fields::from([
            ("environment".to_owned(), store::Choice { value: env.into(), label: String::new() }),
            ("slot".to_owned(), store::Choice { value: slot.into(), label: String::new() }),
        ])
    };
    chosen.profiles = vec![profile("develop", "a"), profile("prod", "b")];
    let asked = asking(json!({ "capability": "vault", "environment": "prod" })).expect("asked");
    let (call, _) = wanted(&asked, Some(&chosen));
    assert_eq!(call.args["environment"], "prod");
    assert_eq!(call.args["profiles"][1]["slot"]["value"], "b");
    assert!(call.args.get("binding").is_none());
}

#[test]
fn what_the_connector_declares_is_checked_before_anything_is_written() {
    let opened =
        json!({ "env": { "VAULT_FILE": "{file:conf}", "MODE": "x" }, "files": { "conf": "a" }, "callback": true });
    let found = declared(&opened).expect("declared");
    assert_eq!(found.files, vec![("conf".to_owned(), "a".to_owned())]);
    assert!(found.callback);
    assert_eq!(declared(&json!({})).expect("nothing"), Declared::default());
    for wrong in [
        json!({ "env": { "1BAD": "x" } }),
        json!({ "env": { "A-B": "x" } }),
        json!({ "env": { "A": 1 } }),
        json!({ "env": [] }),
        json!({ "files": { "../up": "x" } }),
        json!({ "files": { "a/b": "x" } }),
        json!({ "files": { "..": "x" } }),
        json!({ "files": { "big": "x".repeat(MOST_FILE_BYTES + 1) } }),
    ] {
        assert!(declared(&wrong).is_err(), "{wrong}");
    }
}

#[test]
fn the_files_are_private_and_the_variables_point_at_them() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let folder = dir.path().join("t");
    let given = Declared {
        variables: vec![("CONF".into(), "{file:conf}".into()), ("OTHER".into(), "{file:none} left".into())],
        files: vec![("conf".into(), "secret".into())],
        callback: false,
    };
    let environment = materialize(&folder, &given)?;
    let file = folder.join("conf");
    assert_eq!(environment[0], ("CONF".to_owned(), file.to_string_lossy().into_owned()));
    assert_eq!(environment[1].1, "{file:none} left");
    assert_eq!(std::fs::read_to_string(&file)?, "secret");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file)?.permissions().mode() & 0o077, 0);
        assert_eq!(std::fs::metadata(&folder)?.permissions().mode() & 0o077, 0);
    }
    let bare = dir.path().join("bare");
    materialize(&bare, &Declared { variables: vec![("A".into(), "b".into())], ..Declared::default() })?;
    assert!(!bare.exists(), "no folder is made when no file is declared");
    Ok(())
}

#[test]
fn the_callback_only_answers_on_this_computer() {
    assert!(loopback("http://127.0.0.1:9"));
    assert!(loopback("http://localhost:9/"));
    assert!(loopback("http://[::1]:9"));
    assert!(!loopback("https://127.0.0.1:9"));
    assert!(!loopback("http://app.example.com"));
    assert!(!loopback("http://10.0.0.1:9"));
}

#[test]
fn the_callback_command_runs_this_program_with_the_token_url() {
    let given = callback_of("http://127.0.0.1:9/api/leases/t").expect("callback");
    let command = given["command"].as_str().expect("command");
    assert!(command.starts_with('"'));
    assert!(command.ends_with(&format!("\" {FETCH_COMMAND} http://127.0.0.1:9/api/leases/t")), "{command}");
    assert_eq!(given["url"], "http://127.0.0.1:9/api/leases/t");
}

#[test]
fn the_callback_answer_is_the_body_and_a_plain_type() {
    let typed = answer_of(&json!({ "body": "{}", "type": "application/json" })).expect("answer");
    assert_eq!(typed, Answer { body: "{}".into(), kind: "application/json".into() });
    let plain = answer_of(&json!({ "body": "x", "type": "bad\r\nheader" })).expect("answer");
    assert_eq!(plain.kind, PLAIN);
    assert!(answer_of(&json!({ "body": 3 })).is_err());
}
