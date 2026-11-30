use super::*;

fn environment() -> Environment {
    Environment {
        cwd: "/repo".into(),
        platform: "macOS",
        date: "2026-11-07".into(),
        model: "Qwen3.8 27B 8-bit".into(),
        ..Environment::default()
    }
}

#[test]
fn speaks_as_brand_and_never_as_another_product() {
    let mut everything = environment();
    everything.tools = vec![concat!("mcp__", brand::command!(), "_memory__memory_search").to_owned()];
    let prompt = system(&everything);
    assert!(prompt.starts_with(concat!("You are ", brand::name!(), ", an interactive agent")));
    for other in ["Acme", "AcmeCo", "acme.test", "1Password", "ACME.md", brand::COMPANY] {
        assert!(!prompt.contains(other), "the prompt names {other}");
    }
}

#[test]
fn knows_that_configuring_means_its_own_files() {
    let prompt = system(&environment());
    for file in ["settings.json", "mcp.json", "hooks/", "skills/"] {
        assert!(prompt.contains(&format!("~/{}/", brand::DIR)), "names the user's folder");
        assert!(prompt.contains(file), "names {file}");
    }
    assert!(prompt.contains("Never edit another app's configuration"));
}

#[test]
fn offers_the_sections_of_the_tools_the_run_has() {
    assert!(!system(&environment()).contains("# Memory"));
    let mut granted = environment();
    granted.tools = vec![concat!("mcp__", brand::command!(), "_memory__memory_search").into()];
    assert!(system(&granted).contains("# Memory"));
}

#[test]
fn names_the_folders_added_to_the_project() {
    assert!(!system(&environment()).contains("Additional working directories"));
    let mut added = environment();
    added.added_dirs = vec!["/shared".into(), "/home/a/notes".into()];
    assert!(
        system(&added)
            .contains("- Working directory: /repo\n- Additional working directories: /shared, /home/a/notes\n")
    );
}

#[test]
fn shows_the_top_level_of_the_working_directory_when_known() {
    let unknown = system(&environment());
    assert!(!unknown.contains("is empty") && !unknown.contains("Top level"));
    let mut empty = environment();
    empty.top_level = Some(Vec::new());
    assert!(system(&empty).contains(
        "- Today: 2026-11-07\n- The working directory was empty when the conversation started (no files or folders except hidden ones starting with `.`), so there is nothing in it to list, search or read: do not call Glob, Grep or Read on it, nor start an agent to explore it, before you have created files. This is not updated as you work.\n"
    ));
    let mut listed = environment();
    listed.top_level = Some(vec!["README.md".into(), "src/".into()]);
    assert!(system(&listed).contains(
        "- Today: 2026-11-07\n- Top level of the working directory when the conversation started (hidden entries left out, not updated as you work): README.md, src/\n"
    ));
}

#[test]
fn says_the_time_zone_beside_the_date_when_it_is_known() {
    let mut zoned = environment();
    zoned.time_zone = "America/Sao_Paulo, UTC-03:00".into();
    let built_in = |environment: &Environment| {
        let prompt = content::render_in(None, "prompts/system.js", &content::with_brand(&environment.data()));
        prompt.lines().find(|line| line.starts_with("- Today")).unwrap_or_default().to_owned()
    };
    assert_eq!(built_in(&zoned), "- Today: 2026-11-07 (time zone America/Sao_Paulo, UTC-03:00)");
    assert_eq!(built_in(&environment()), "- Today: 2026-11-07");
}

#[test]
fn says_when_the_repository_has_no_commits_yet() {
    let mut environment = environment();
    environment.git = Some(GitSnapshot { branch: "main".into(), status: String::new(), recent: String::new() });
    assert!(system(&environment).contains("Recent commits: (none yet)\n"));
}

#[test]
fn says_where_it_runs_and_what_git_looked_like() {
    let mut environment = environment();
    environment.git =
        Some(GitSnapshot { branch: "feat/x".into(), status: " M src/a.rs\n".into(), recent: "abc123 fix: a\n".into() });
    let prompt = system(&environment);
    assert!(
        prompt.contains("- Working directory: /repo\n- Git repository: yes\n- Platform: macOS\n- Today: 2026-11-07")
    );
    assert!(prompt.contains("- Model: Qwen3.8 27B 8-bit"));
    assert!(prompt.contains("- Current branch: feat/x"));
    assert!(prompt.contains("Status:\n M src/a.rs\n"));
    assert!(prompt.contains("Recent commits:\nabc123 fix: a"));
}

#[test]
fn carries_each_instruction_file_with_who_wrote_it() {
    let mut environment = environment();
    environment.instructions = vec![
        Instructions {
            path: concat!("/home/", brand::dir!(), "/", brand::instructions!()).into(),
            scope: Scope::User,
            text: "Be brief.\n".into(),
        },
        Instructions {
            path: concat!("/repo/", brand::instructions!()).into(),
            scope: Scope::Project,
            text: "Use tabs.".into(),
        },
    ];
    let prompt = system(&environment);
    let user = prompt
        .find(concat!("Contents of /home/", brand::dir!(), "/", brand::instructions!(), " (the user's private"))
        .expect("user's");
    let project = prompt
        .find(concat!("Contents of /repo/", brand::instructions!(), " (the project's instructions"))
        .expect("project's");
    assert!(user < project);
    assert!(prompt.contains("kept in the repository):\n\nUse tabs."));
    assert!(prompt.contains("take precedence over any default behaviour"));
}

#[test]
fn finds_brand_md_first_then_agents_md() {
    let home = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    std::fs::create_dir(home.path().join(brand::DIR)).expect("dir");
    std::fs::write(home.path().join(concat!(brand::dir!(), "/", brand::instructions!())), "mine").expect("write");
    std::fs::write(repo.path().join(brand::INSTRUCTIONS), "project").expect("write");
    std::fs::write(repo.path().join("ACME.md"), "not ours").expect("write");
    std::fs::write(repo.path().join("AGENTS.md"), "older").expect("write");
    std::fs::write(repo.path().join(brand::LOCAL_INSTRUCTIONS), "local").expect("write");
    let found: Vec<(Scope, String)> =
        instructions(repo.path(), Some(home.path())).into_iter().map(|file| (file.scope, file.text)).collect();
    assert_eq!(
        found,
        vec![
            (Scope::User, "mine".into()),
            (Scope::Project, "project".into()),
            (Scope::Project, "older".into()),
            (Scope::Local, "local".into()),
        ]
    );
}

#[test]
fn reads_a_real_repository() {
    let repo = tempfile::tempdir().expect("repo");
    assert_eq!(snapshot(repo.path()), None, "not a repository");
    let git = |args: &[&str]| {
        let ok = platform::command("git").arg("-C").arg(repo.path()).args(args).output().expect("git");
        assert!(ok.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    let fresh = snapshot(repo.path()).expect("a repository without commits");
    assert_eq!((fresh.branch.as_str(), fresh.recent.as_str()), ("main", ""));
    git(&["-c", "user.name=T", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "first"]);
    std::fs::write(repo.path().join("a.txt"), "a").expect("write");
    let found = snapshot(repo.path()).expect("snapshot");
    assert_eq!(found.branch, "main");
    assert!(found.status.contains("?? a.txt"), "{found:?}");
    assert!(found.recent.contains("first"));
}

#[test]
fn lists_the_skills_and_asks_for_the_ones_the_user_picked() {
    let mut environment = environment();
    environment.skills = "- release: Cuts a release.".into();
    assert!(system(&environment).contains("# Skills\nThese skills are available through the Skill tool."));
    assert!(
        system(&environment).contains("approach. Use only the names listed; do not guess.\n- release: Cuts a release.")
    );
    assert!(!system(&super::tests::environment()).contains("# Skills"));

    let model = domain::ModelOption::new("m", "M");
    let request = PromptRequest::plain("/r".into(), "Ship it", model);
    assert_eq!(user_message(&request), "Ship it");
}

#[test]
fn instructions_load_ancestors_imports_once_and_keep_code_literals() {
    let repo = tempfile::tempdir().expect("repo");
    std::fs::create_dir(repo.path().join(".git")).expect("trust root");
    std::fs::create_dir_all(repo.path().join("docs")).expect("docs");
    std::fs::create_dir_all(repo.path().join("src/module")).expect("module");
    std::fs::write(repo.path().join(brand::INSTRUCTIONS),"Root instructions\n@docs/guide.md\n<!-- private maintainer comment -->\n```md\n@not-an-import.md\n<!-- code literal -->\n```\n").expect("root");
    std::fs::write(repo.path().join("docs/guide.md"), concat!("Imported guidance\n@../", brand::instructions!(), "\n"))
        .expect("import");
    std::fs::write(repo.path().join(concat!("src/", brand::local_instructions!())), "Package-local guidance")
        .expect("local");
    let files = instructions(&repo.path().join("src/module"), None);
    let text = files.iter().map(|f| f.text.as_str()).collect::<Vec<_>>().join("\n");
    assert_eq!(text.matches("Root instructions").count(), 1);
    assert_eq!(text.matches("Imported guidance").count(), 1);
    assert!(!text.contains("private maintainer comment"));
    assert!(text.contains("<!-- code literal -->"));
    assert!(text.find("Root instructions") < text.find("Package-local guidance"));
    assert!(!text.contains("not-an-import.md:"));
}
#[test]
fn project_import_cannot_read_a_sibling_private_file() {
    let root = tempfile::tempdir().expect("root");
    let repo = root.path().join("repo");
    std::fs::create_dir_all(repo.join(".git")).expect("repo");
    std::fs::write(root.path().join("private.md"), "PRIVATE-SENTINEL").expect("private fixture");
    std::fs::write(repo.join(brand::INSTRUCTIONS), "@../private.md").expect("root instructions");
    let text = instructions(&repo, None).into_iter().map(|f| f.text).collect::<String>();
    assert!(!text.contains("PRIVATE-SENTINEL"));
    assert!(text.contains("outside the trusted directory"));
}

#[test]
fn the_turn_reminder_guides_planning() {
    use domain::PermissionMode;
    let planning = reminder(PermissionMode::Plan, 0, false, true);
    assert!(planning.contains("Planning mode is on.") && planning.contains("**Verification**"));
    assert!(planning.contains("started empty") && planning.contains("write the plan yourself"), "{planning}");
    let sub_agent = reminder(PermissionMode::Plan, 1, false, true);
    assert!(sub_agent.contains("Bash is not offered") && !sub_agent.contains("Planning mode is on."));
    let asking = reminder(PermissionMode::Auto, 0, false, true);
    assert!(!asking.contains("Planning") && !asking.contains("undefined"), "{asking}");
}

#[test]
fn an_agent_that_presents_no_plan_is_only_told_to_read_and_one_that_asks_is_told_to_wait() {
    use domain::PermissionMode;
    let reading = reminder(PermissionMode::Plan, 0, false, false);
    assert!(reading.contains("Read-only mode is on") && !reading.contains("ExitPlanMode"), "{reading}");
    let asking = reminder(PermissionMode::Ask, 0, false, true);
    assert!(asking.contains("Ask mode is on.") && !asking.contains("Auto mode is on"), "{asking}");
}

#[test]
fn a_teammate_is_not_given_the_lead_planner_s_instructions() {
    use domain::PermissionMode;
    let teammate = reminder(PermissionMode::Plan, 0, true, true);
    assert!(!teammate.contains("Planning mode is on."), "{teammate}");
    assert!(teammate.contains("do not call ExitPlanMode") && teammate.contains("not the lead"), "{teammate}");
    assert!(!teammate.contains("Collect background agent reports"), "{teammate}");
    let working = reminder(PermissionMode::Auto, 0, true, true);
    assert!(working.contains("You are a teammate") && working.contains("Auto mode is on"), "{working}");
}

#[test]
fn lines_the_plugins_declare_join_the_environment_after_the_model() {
    assert!(!system(&environment()).contains("Echo servers"));
    let mut served = environment();
    served.declared = vec!["Echo servers: alpha (.alpha)".into(), "Second line".into()];
    assert!(system(&served).contains("- Model: Qwen3.8 27B 8-bit\n- Echo servers: alpha (.alpha)\n- Second line\n"));
}

#[test]
fn passes_on_what_connected_servers_say_about_their_tools() {
    assert!(!system(&environment()).contains("# MCP server instructions"));
    let mut served = environment();
    served.mcp_instructions = vec![
        McpInstructions {
            server: "chat".into(),
            text: "Events arrive as <channel>. Reply with the reply tool.".into(),
        },
        McpInstructions { server: "docs".into(), text: format!("{}END", "x".repeat(MCP_INSTRUCTIONS + 10)) },
    ];
    let prompt = system(&served);
    let section = prompt.split("# MCP server instructions").nth(1).unwrap_or_else(|| panic!("the section: {prompt}"));
    assert!(section.contains("## chat\nEvents arrive as <channel>. Reply with the reply tool."), "{section}");
    assert!(section.contains("## docs\n"), "{section}");
    assert!(!section.contains("END"), "long instructions are cut");
}

#[test]
fn names_the_session_language_only_when_one_is_set() {
    assert!(!system(&environment()).contains("# Language"));
    let mut spoken = environment();
    spoken.language = Some("Spanish".into());
    let prompt = system(&spoken);
    assert!(prompt.contains("# Language\nReply and write everything"), "{prompt}");
    assert!(prompt.contains("in Spanish."));
}

#[test]
fn stable_additions_come_before_the_volatile_environment() {
    let prompt = system(&Environment { appended: "\n\n# Agent instructions (x)\nSTABLE".into(), ..environment() });
    let stable = prompt.find("STABLE").expect("appended");
    let volatile = prompt.find("# Environment").expect("environment");
    assert!(stable < volatile, "{prompt}");
    assert!(prompt.contains("- Today: 2026-11-07"));
}

fn rust_files(dir: &std::path::Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") && !path.ends_with("tests.rs") {
            found.push(std::fs::read_to_string(&path).expect("source"));
        }
    }
}

fn asked_by(source: &str) -> Vec<String> {
    let after = |mark: &str| {
        let parts: Vec<String> =
            source.split(mark).skip(1).filter_map(|rest| Some(rest.split_once('"')?.0.to_owned())).collect();
        parts
    };
    let named = after("prompt::text(\"").into_iter().map(|name| format!("prompts/{name}.js"));
    let paths = after("\"prompts/").into_iter().filter(|rest| !rest.contains('{') && (rest.ends_with(".js") || rest.ends_with(".md")));
    named.chain(paths.map(|rest| format!("prompts/{rest}"))).collect()
}

#[test]
fn every_prompt_the_engine_asks_for_by_name_is_shipped_with_a_text() {
    let mut sources = Vec::new();
    rust_files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut sources);
    let asked: std::collections::BTreeSet<String> = sources.iter().flat_map(|source| asked_by(source)).collect();
    assert!(asked.len() >= 17, "{asked:?}");
    for path in &asked {
        assert!(content::builtin_text(path).is_some_and(|text| !text.trim().is_empty()), "{path} is asked for by name");
    }
}
