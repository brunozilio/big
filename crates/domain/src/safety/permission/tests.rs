use std::path::PathBuf;

use super::*;
use crate::PermissionMode;

const CWD: &str = "/work/rocket";

fn bounds() -> Bounds {
    Bounds::of(vec![PathBuf::from(CWD)], vec![PathBuf::from("/data/results")])
}

fn context<'a>(mode: PermissionMode, remembered: &'a Remembered, bounds: &'a Bounds) -> PolicyContext<'a> {
    PolicyContext { mode, ceiling: None, remembered, bounds, no_prompts: false, allowed: None }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Reads,
    ReadsOutside,
    Edits,
    EditsGuarded,
    Executes,
    Commands,
    Fetches,
    OnDevice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Allow,
    Ask,
    Deny,
}

fn expected(mode: PermissionMode, access: Access) -> Outcome {
    match (mode, access) {
        (_, Access::Reads) => Outcome::Allow,
        (_, Access::ReadsOutside) => Outcome::Ask,
        (PermissionMode::Plan, Access::Commands | Access::Fetches) => Outcome::Allow,
        (PermissionMode::Plan, Access::OnDevice) => Outcome::Ask,
        (PermissionMode::Plan, _) => Outcome::Deny,
        (PermissionMode::Auto, Access::Edits) => Outcome::Allow,
        (_, Access::Commands | Access::Fetches | Access::OnDevice) => expected(mode, Access::Executes),
        _ => Outcome::Ask,
    }
}

fn outcome(verdict: &Verdict) -> Outcome {
    match verdict {
        Verdict::Allow => Outcome::Allow,
        Verdict::Ask { .. } => Outcome::Ask,
        Verdict::Deny(_) => Outcome::Deny,
    }
}

fn place(path: &str) -> Place {
    Place::at(path)
}

fn cases() -> Vec<(&'static str, &'static str, Vec<Effect>, Access)> {
    vec![
        ("Read", "src/a.rs", vec![Effect::ReadPath(place("/work/rocket/src/a.rs"))], Access::Reads),
        ("Read", "/etc/hosts", vec![Effect::ReadPath(place("/etc/hosts"))], Access::ReadsOutside),
        ("Read", "saved", vec![Effect::ReadPath(place("/data/results/call_1.txt"))], Access::Reads),
        ("Grep", "todo", vec![Effect::ReadTree(place("/opt/lib"))], Access::ReadsOutside),
        ("Write", "src/a.rs", vec![Effect::WritePath(place("/work/rocket/src/a.rs"))], Access::Edits),
        ("Write", "/home/ana/.zshrc", vec![Effect::WritePath(place("/home/ana/.zshrc"))], Access::EditsGuarded),
        ("Edit", "config", vec![Effect::WritePath(place("/work/rocket/.git/config"))], Access::EditsGuarded),
        ("Write", "hook", vec![Effect::WritePath(place("/work/rocket/.git/hooks/pre-commit"))], Access::EditsGuarded),
        ("Bash", "ls -la", vec![Effect::exec("ls -la")], Access::Commands),
        ("Bash", "cargo build", vec![Effect::exec("cargo build")], Access::Commands),
        ("WebFetch", "https://docs.rs/x", vec![Effect::Fetch { host: Some("docs.rs".into()) }], Access::Fetches),
        ("WebSearch", "rust", vec![Effect::Fetch { host: None }], Access::Fetches),
        ("Upload", "https://x.dev", vec![Effect::Net { host: Some("x.dev".into()) }], Access::Executes),
        ("Fetch", "and run", vec![Effect::Fetch { host: None }, Effect::exec("sh")], Access::Executes),
        (
            "Fetch",
            "and write",
            vec![Effect::Fetch { host: None }, Effect::WritePath(place("/work/rocket/a"))],
            Access::Executes,
        ),
        ("Agent", "explore", vec![Effect::Spawn(SpawnKind::Agent)], Access::Reads),
        ("ScheduleWakeup", "later", vec![Effect::Spawn(SpawnKind::Schedule)], Access::Executes),
        ("mcp__board__search", "bug", vec![Effect::Remote { server: "board".into() }], Access::Executes),
        (
            "mcp__probe__look",
            "site",
            vec![Effect::Remote { server: device_server() }],
            Access::OnDevice,
        ),
        (
            "mcp__probe__mixed",
            "site",
            vec![Effect::Remote { server: device_server() }, Effect::exec("sh")],
            Access::Executes,
        ),
        ("Deploy", "prod", vec![Effect::Declared(Declared::Executes)], Access::Executes),
        ("Format", "a.rs", vec![Effect::Declared(Declared::Edits)], Access::Edits),
        ("TaskList", "", vec![], Access::Reads),
    ]
}

#[test]
fn every_tool_in_every_mode_gets_the_mode_table_s_verdict() {
    let none = Remembered::default();
    let bounds = bounds();
    for (tool, subject, effects, access) in cases() {
        for mode in PermissionMode::ALL {
            let call = Call { tool, subject, effects: &effects };
            let verdict = PolicyEngine::decide(&call, &context(mode, &none, &bounds));
            assert_eq!(outcome(&verdict), expected(mode, access), "{tool} {effects:?} {mode:?}: {verdict:?}");
        }
    }
}

#[test]
fn a_command_goes_to_review_until_it_is_remembered() {
    let bounds = bounds();
    let effects = [Effect::exec("cargo test")];
    let call = Call { tool: "Bash", subject: "cargo test", effects: &effects };
    let mut remembered = Remembered::default();
    let judged = PolicyEngine::judge(&call, &context(PermissionMode::Auto, &remembered, &bounds));
    assert_eq!(judged.verdict, Verdict::Ask { reason: Reason::Mode, rememberable: true });
    remembered.remember("Bash", judged.standing, &judged.subject);
    assert_eq!(PolicyEngine::decide(&call, &context(PermissionMode::Auto, &remembered, &bounds)), Verdict::Allow);
}

#[test]
fn a_guarded_write_names_its_guard_and_unattended_asks_are_denied() {
    let bounds = bounds();
    let none = Remembered::default();
    let effects = [Effect::WritePath(place("/work/rocket/.git/hooks/pre-commit"))];
    let call = Call { tool: "Edit", subject: "pre-commit", effects: &effects };
    let judged = PolicyEngine::judge(&call, &context(PermissionMode::Auto, &none, &bounds));
    assert!(matches!(judged.verdict, Verdict::Ask { reason: Reason::Guarded { guard: Guard::GitFolder, .. }, .. }));
    let unattended = PolicyContext { no_prompts: true, ..context(PermissionMode::Auto, &none, &bounds) };
    assert!(unattended.settled(judged.verdict, |reason| reason.kind().into()).denies());
}

#[test]
fn a_write_into_a_read_only_folder_is_denied_even_when_listed_but_reading_it_is_allowed() {
    let bounds = bounds().consulting(vec![PathBuf::from("/src/config")]);
    let none = Remembered::default();
    let write = [Effect::WritePath(place("/src/config/app.yml"))];
    let call = Call { tool: "Write", subject: "app.yml", effects: &write };
    let allowed = Allowed::of([Grant::Tool("Write".into())]);
    let cx = PolicyContext { allowed: Some(&allowed), ..context(PermissionMode::Auto, &none, &bounds) };
    let judged = PolicyEngine::judge(&call, &cx);
    assert!(matches!(&judged.verdict, Verdict::Deny(why) if why.contains("read-only")), "{:?}", judged.verdict);
    let read = [Effect::ReadPath(place("/src/config/app.yml"))];
    let reading = Call { tool: "Read", subject: "app.yml", effects: &read };
    assert_eq!(PolicyEngine::decide(&reading, &context(PermissionMode::Auto, &none, &bounds)), Verdict::Allow);
    let own = [Effect::WritePath(place("/work/rocket/src/main.rs"))];
    let editing = Call { tool: "Write", subject: "main.rs", effects: &own };
    assert_eq!(PolicyEngine::decide(&editing, &context(PermissionMode::Auto, &none, &bounds)), Verdict::Allow);
}

#[test]
fn the_ceiling_caps_the_mode() {
    let bounds = bounds();
    let none = Remembered::default();
    let effects = [Effect::WritePath(place("/work/rocket/src/a.rs"))];
    let call = Call { tool: "Write", subject: "src/a.rs", effects: &effects };
    let capped = PolicyContext { ceiling: Some(PermissionMode::Plan), ..context(PermissionMode::Auto, &none, &bounds) };
    assert!(PolicyEngine::decide(&call, &capped).denies());
}

#[test]
fn with_the_list_every_mode_asks_for_what_is_not_on_it_and_lets_through_what_is() {
    let bounds = bounds();
    let none = Remembered::default();
    let list = Allowed::of([
        Grant::Command("cargo test".into()),
        Grant::Site("*.gov.br".into()),
        Grant::Tool("mcp__board__*".into()),
    ]);
    let probe = device_server();
    let judged = |tool: &str, effects: Vec<Effect>, mode| {
        let call = Call { tool, subject: "", effects: &effects };
        let cx = PolicyContext { allowed: Some(&list), ..context(mode, &none, &bounds) };
        outcome(&PolicyEngine::decide(&call, &cx))
    };
    for mode in PermissionMode::ALL {
        assert_eq!(
            judged("Bash", vec![Effect::exec("cargo test -p x && cargo test")], mode),
            Outcome::Allow,
            "{mode:?}"
        );
        assert_eq!(judged("Bash", vec![Effect::exec("cargo test; rm -rf /")], mode), Outcome::Ask, "{mode:?}");
        assert_eq!(judged("Bash", vec![Effect::exec("cargo build")], mode), Outcome::Ask, "{mode:?}");
        let page =
            |host: &str| vec![Effect::Remote { server: probe.clone() }, Effect::Fetch { host: Some(host.into()) }];
        assert_eq!(judged("mcp__p__read", page("www.gov.br"), mode), Outcome::Allow, "{mode:?}");
        assert_eq!(judged("mcp__p__read", page("evil.dev"), mode), Outcome::Ask, "{mode:?}");
        let unknown = vec![Effect::Remote { server: probe.clone() }, Effect::Fetch { host: None }];
        assert_eq!(judged("mcp__p__act", unknown, mode), Outcome::Ask, "{mode:?}");
        assert_eq!(
            judged("mcp__p__list", vec![Effect::Remote { server: probe.clone() }], mode),
            Outcome::Allow
        );
    }
    let board = || vec![Effect::Remote { server: "board".into() }];
    assert_eq!(judged("mcp__board__search", board(), PermissionMode::Auto), Outcome::Allow);
    assert_eq!(
        judged("mcp__forge__merge", vec![Effect::Remote { server: "forge".into() }], PermissionMode::Auto),
        Outcome::Ask
    );
    assert_eq!(judged("mcp__board__search", board(), PermissionMode::Plan), Outcome::Deny);
    let edit = vec![Effect::WritePath(place("/work/rocket/src/a.rs"))];
    assert_eq!(judged("Write", edit, PermissionMode::Auto), Outcome::Allow);
}

#[test]
fn always_allowing_learns_the_command_prefix_the_site_or_the_tool() {
    let learned = |tool: &str, effects: Vec<Effect>| Allowed::learned(&Call { tool, subject: "", effects: &effects });
    assert_eq!(
        learned("Bash", vec![Effect::exec("cargo test --workspace && git status -s")]),
        [Grant::Command("cargo test".into()), Grant::Command("git status".into())]
    );
    assert_eq!(learned("Bash", vec![Effect::exec("ls -la src")]), [Grant::Command("ls".into())]);
    let probe = device_server();
    let page = vec![Effect::Remote { server: probe }, Effect::Fetch { host: Some("www.gov.br".into()) }];
    assert_eq!(learned("mcp__p__open", page), [Grant::Site("www.gov.br".into())]);
    assert_eq!(
        learned("mcp__board__search", vec![Effect::Remote { server: "board".into() }]),
        [Grant::Tool("mcp__board__search".into())]
    );
    let mut list = Allowed::default();
    assert!(list.add(Grant::Site("https://Docs.rs/serde".into())));
    assert!(!list.add(Grant::Site("docs.rs".into())));
    assert!(list.site_allowed("docs.rs") && !list.site_allowed("api.docs.rs") && !list.site_allowed("notdocs.rs"));
    assert!(list.remove(&Grant::Site("docs.rs".into())));
    assert!(list.add(Grant::Site("*.Gov.br".into())));
    assert_eq!(list.rules(), [Rule::from(Grant::Site("*.gov.br".into()))]);
    assert!(list.site_allowed("www.gov.br") && list.site_allowed("sso.acesso.gov.br"));
    assert!(!list.site_allowed("gov.br") && !list.site_allowed("evilgov.br"));
}

#[test]
fn the_starting_list_reads_and_builds_but_never_writes_through_a_redirection() {
    let bounds = bounds();
    let none = Remembered::default();
    let layer = r#"{ "commands": ["ls", "grep", "tail", "cat", "tool status", "tool check"] }"#;
    let list = Allowed::of(Starting::read(&[layer.into()]).0.grants());
    let judged = |command: &str| {
        let effects = vec![Effect::exec(command)];
        let call = Call { tool: "Bash", subject: "", effects: &effects };
        let cx = PolicyContext { allowed: Some(&list), ..context(PermissionMode::Auto, &none, &bounds) };
        outcome(&PolicyEngine::decide(&call, &cx))
    };
    for command in ["tool status -s", "ls -la | grep x", "tool check 2>&1 | tail -5", "cat a.rs > /dev/null"] {
        assert_eq!(judged(command), Outcome::Allow, "{command}");
    }
    for command in ["cat a.rs > b.rs", "echo x >> ~/.zshrc", "rm -rf target", "tool push", "curl x.dev"] {
        assert_eq!(judged(command), Outcome::Ask, "{command}");
    }
}

#[test]
fn suggestions_are_read_from_rules_and_the_risky_ones_dropped() {
    let answer = r#"Aqui: {"rules":[
        {"rule":"Bash(tool verify run:*)","why":"verificação do projeto"},
        {"rule":"Bash(other test:*)","why":"script test"},
        {"rule":"Bash(tool push:*)","why":"x"},
        {"rule":"Bash(rm -rf target:*)","why":"x"},
        {"rule":"Bash(tool:*)","why":"x"},
        {"rule":"Bash","why":"x"},
        {"rule":"Site(docs.rs)","why":"docs"},
        {"rule":"WebFetch(domain:*.gov.br)","why":"gov"},
        {"rule":"mcp__desk__*","why":"desk"},
        {"rule":"mcp__*","why":"x"},
        {"rule":"Bash(other test:*)","why":"repetida"}
    ]}"#;
    let runners = ["tool".to_owned()];
    let rules: Vec<String> = parse_suggestions(answer, &runners).iter().map(|s| s.grant.rule()).collect();
    assert_eq!(
        rules,
        ["Bash(tool verify run:*)", "Bash(other test:*)", "Site(docs.rs)", "Site(*.gov.br)", "mcp__desk__*"]
    );
    let lone = r#"{"rules":[{"rule":"Bash(tool:*)"}]}"#;
    assert_eq!(parse_suggestions(lone, &[]).len(), 1, "only a declared runner is refused alone");
    assert!(parse_suggestions("sem json", &runners).is_empty());
}

#[test]
fn a_tool_rule_must_name_a_tool_and_a_new_rule_can_go_first() {
    let mut list = Allowed::of([Grant::Command("ls".into())]);
    for bad in ["qualquer coisa", "mcp__", "mcp__board", "mcp____x", "web fetch", "rm -rf"] {
        assert!(!list.add(Grant::Tool(bad.into())), "{bad}");
    }
    for good in ["WebSearch", "mcp__board__search", "mcp__notes__*", "mcp__big_probe__get_page*"] {
        assert!(list.add(Grant::Tool(good.into())), "{good}");
    }
    assert!(list.add_first(Grant::Site("docs.rs".into())));
    assert!(!list.add_first(Grant::Site("docs.rs".into())));
    assert_eq!(list.rules()[0].grant, Grant::Site("docs.rs".into()));
}

#[test]
fn deny_beats_ask_beats_allow_and_an_ask_rule_cannot_be_remembered() {
    let bounds = bounds();
    let none = Remembered::default();
    let list = Allowed::of([
        Rule::from(Grant::Command("git".into())),
        Rule::new(Grant::Command("git push".into()), Behavior::Ask),
        Rule::new(Grant::Command("git push --force".into()), Behavior::Deny),
        Rule::new(Grant::Site("evil.dev".into()), Behavior::Deny),
        Rule::new(Grant::Tool("Write".into()), Behavior::Ask),
    ]);
    let judged = |tool: &str, effects: Vec<Effect>| {
        let call = Call { tool, subject: "", effects: &effects };
        let cx = PolicyContext { allowed: Some(&list), ..context(PermissionMode::Auto, &none, &bounds) };
        PolicyEngine::decide(&call, &cx)
    };
    assert_eq!(judged("Bash", vec![Effect::exec("git status")]), Verdict::Allow);
    assert_eq!(
        judged("Bash", vec![Effect::exec("git status && git push origin main")]),
        Verdict::Ask { reason: Reason::Listed, rememberable: false }
    );
    assert!(matches!(judged("Bash", vec![Effect::exec("git push --force")]), Verdict::Deny(_)));
    assert!(matches!(judged("WebFetch", vec![Effect::Fetch { host: Some("evil.dev".into()) }]), Verdict::Deny(_)));
    let edit = vec![Effect::WritePath(place("/work/rocket/src/a.rs"))];
    assert_eq!(judged("Write", edit), Verdict::Ask { reason: Reason::Listed, rememberable: false });
    assert_eq!(judged("Bash", vec![Effect::exec("ls")]), Verdict::Ask { reason: Reason::Mode, rememberable: true });
    let mut changed = list.clone();
    assert!(changed.add(Rule::new(Grant::Command("git push".into()), Behavior::Allow)));
    assert_eq!(changed.rules().len(), list.rules().len());
    let saved = serde_json::to_value(&list).expect("json");
    assert_eq!(saved[1], serde_json::json!({ "kind": "command", "value": "git push", "behavior": "ask" }));
    let old: Allowed = serde_json::from_value(serde_json::json!([{ "kind": "site", "value": "gov.br" }])).expect("old");
    assert_eq!(old.rules(), [Rule::from(Grant::Site("gov.br".into()))]);
}

#[test]
fn a_loose_grant_for_everything_is_never_kept_but_a_denial_for_everything_is() {
    let mut list = Allowed::default();
    for grant in [Grant::Site("*".into()), Grant::Command(" * ".into()), Grant::Site("*.com".into())] {
        assert!(!list.add(grant.clone()), "{grant:?}");
        assert!(!list.add(Rule::new(grant.clone(), Behavior::Ask)), "{grant:?}");
        assert!(list.add(Rule::new(grant, Behavior::Deny)));
    }
    assert!(list.rules().iter().all(|rule| rule.behavior == Behavior::Deny));
    assert!(list.add(Grant::Site("*.gov.br".into())));
    assert!(!Rule::from(Grant::Command("git *".into())).loose());
}

fn declared(effects: &[crate::operation::Kind], risk: crate::operation::Risk) -> crate::operation::Operation {
    crate::operation::Operation {
        server: "connectors".into(),
        effects: effects.to_vec(),
        risk,
        recipients: vec!["ana@example.com".into()],
        free_text: false,
        permission: crate::operation::Permission::default(),
    }
}

fn operated(
    operation: crate::operation::Operation,
    mode: PermissionMode,
    allowed: Option<&Allowed>,
    remembered: &Remembered,
) -> Verdict {
    let bounds = bounds();
    let effects = [Effect::Operation(operation)];
    let call = Call { tool: "mcp__connectors__mail_send", subject: "", effects: &effects };
    PolicyEngine::decide(&call, &PolicyContext { allowed, ..context(mode, remembered, &bounds) })
}

#[test]
fn what_an_operation_declares_only_tightens_how_it_is_asked() {
    use crate::operation::{Initial, Kind, Permission, Risk};
    let none = Remembered::default();
    let list = Allowed::of([Grant::Tool("mcp__connectors__*".into())]);
    let judged = |operation, mode, allowed| operated(operation, mode, allowed, &none);
    let comment = declared(&[Kind::Write], Risk::Low);
    let asked = Verdict::Ask { reason: Reason::Mode, rememberable: true };
    assert_eq!(judged(comment.clone(), PermissionMode::Auto, None), asked);
    assert_eq!(judged(comment.clone(), PermissionMode::Auto, Some(&list)), Verdict::Allow);
    let send = declared(&[Kind::SendExternal, Kind::Pii], Risk::Medium);
    let strict = |overrode| Verdict::Ask {
        reason: Reason::Declared { why: "declares pii, send-external".into(), overrode },
        rememberable: false,
    };
    assert_eq!(judged(send.clone(), PermissionMode::Auto, None), strict(false));
    assert_eq!(
        judged(send.clone(), PermissionMode::Auto, Some(&list)),
        strict(true),
        "a saved allow no longer applies"
    );
    assert!(judged(send, PermissionMode::Plan, None).denies());
    let risky = declared(&[Kind::Write], Risk::High);
    assert!(matches!(judged(risky, PermissionMode::Auto, None), Verdict::Ask { reason: Reason::Declared { .. }, .. }));
    let always = crate::operation::Operation {
        permission: Permission { default: Initial::Ask, always_ask: true },
        ..comment.clone()
    };
    assert!(matches!(
        judged(always, PermissionMode::Auto, Some(&list)),
        Verdict::Ask { reason: Reason::Declared { .. }, .. }
    ));
    let loose = crate::operation::Operation {
        permission: Permission { default: Initial::Allow, always_ask: false },
        ..comment.clone()
    };
    assert_eq!(judged(loose, PermissionMode::Auto, None), asked, "allow never loosens: it is asked like ask");
    let refused =
        crate::operation::Operation { permission: Permission { default: Initial::Deny, always_ask: false }, ..comment };
    assert!(judged(refused.clone(), PermissionMode::Auto, None).denies());
    assert_eq!(judged(refused, PermissionMode::Auto, Some(&list)), Verdict::Allow, "only the user's list releases it");
    assert!(!Reason::Declared { why: String::new(), overrode: false }.reviewable());
}

#[test]
fn removing_an_install_is_asked_each_time_whatever_was_allowed_for_the_tool_or_for_installing() {
    let named = |name: &str| ("echoes".to_owned(), name.to_owned(), format!("change {name}"));
    let (plugin, name, what) = named("alpha");
    let install = Effect::Install { plugin, name, what };
    let (plugin, name, what) = named("alpha");
    let remove = Effect::Uninstall { plugin, name, what };
    let list = Allowed::of([Grant::Tool("Echoes".into())]);
    let mut remembered = Remembered::default();
    remembered.remember("Echoes", Standing::Acts, "a");
    let bounds = bounds();
    let judged = |effects: &[Effect], mode, allowed: Option<&Allowed>| {
        let call = Call { tool: "Echoes", subject: "a", effects };
        PolicyEngine::decide(&call, &PolicyContext { allowed, ..context(mode, &remembered, &bounds) })
    };
    let asked = Verdict::Ask { reason: Reason::Mode, rememberable: false };
    for mode in [PermissionMode::Ask, PermissionMode::Auto] {
        for allowed in [None, Some(&list)] {
            assert_eq!(judged(std::slice::from_ref(&install), mode, allowed), Verdict::Allow, "already allowed");
            assert_eq!(judged(std::slice::from_ref(&remove), mode, allowed), asked);
            assert_eq!(judged(&[install.clone(), remove.clone()], mode, allowed), asked);
        }
    }
    assert!(judged(std::slice::from_ref(&remove), PermissionMode::Plan, None).denies());
    let both = [install, remove];
    assert!(Allowed::learned(&Call { tool: "Echoes", subject: "a", effects: &both }).is_empty());
    let denied = Allowed::of([Rule::new(Grant::Tool("Echoes".into()), Behavior::Deny)]);
    assert!(judged(&both, PermissionMode::Auto, Some(&denied)).denies());
}

#[test]
fn a_remembered_always_for_an_action_now_strict_is_reported_as_overridden() {
    use crate::operation::{Kind, Risk};
    let mut remembered = Remembered::default();
    remembered.remember("mcp__connectors__mail_send", Standing::Acts, "");
    let verdict = operated(declared(&[Kind::SendExternal], Risk::Medium), PermissionMode::Auto, None, &remembered);
    assert!(matches!(verdict, Verdict::Ask { reason: Reason::Declared { overrode: true, .. }, rememberable: false }));
    let unattended = verdict.without_the_user(|reason| reason.kind().into());
    assert_eq!(unattended, Verdict::Deny("declared".into()));
}

fn device_server() -> String {
    let server = crate::devices::server_name("probe");
    crate::devices::declare(&server);
    server
}
