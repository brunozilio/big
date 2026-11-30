use domain::Extensions;
use serde_json::json;

use super::*;

fn skill(dir: &Path, name: &str, description: &str) {
    std::fs::create_dir_all(dir.join(name)).expect("dir");
    let text = format!("---\nname: {name}\ndescription: {description}\n---\n\n# {name}\n\nDo the {name} thing.\n");
    std::fs::write(dir.join(name).join("SKILL.md"), text).expect("write");
}

#[test]
fn finds_the_project_s_the_user_s_and_the_host_s_skills() {
    let repo = tempfile::tempdir().expect("repo");
    let home = tempfile::tempdir().expect("home");
    let plugin = tempfile::tempdir().expect("plugin");
    skill(&repo.path().join(concat!(brand::dir!(), "/skills")), "release", "Cuts a release.");
    skill(&home.path().join(concat!(brand::dir!(), "/skills")), "release", "The user's copy.");
    skill(&home.path().join(concat!(brand::dir!(), "/skills")), "morning", "The morning briefing.");
    skill(&plugin.path().join("skills"), "dataviz", "Charts.");
    let extensions = Extensions { dirs: vec![plugin.path().to_path_buf()], ..Extensions::default() };
    let found = discover(Folder::at(repo.path(), &extensions), Some(home.path()));
    let names: Vec<(&str, &str)> = found.iter().map(|s| (s.name.as_str(), s.description.as_str())).collect();
    assert_eq!(
        &names[..3],
        [("release", "Cuts a release."), ("morning", "The morning briefing."), ("dataviz", "Charts.")],
        "the project's, the user's and the host's first"
    );
    let shipped = content::builtin_files("skills/").into_iter().filter(|(path, _)| path.ends_with("/SKILL.md"));
    let shipped = shipped.filter_map(|(path, _)| path.split('/').nth(1).map(str::to_owned)).count();
    assert_eq!(names[3..].len(), shipped, "then the ones that ship");
    assert_eq!(listing(&found[..1]), "- release: Cuts a release.");

    let workspace = Workspace::new("/");
    let dataviz = found.iter().find(|skill| skill.name == "dataviz").expect("dataviz");
    let loaded = load_for(dataviz, "bar chart", &workspace);
    assert!(!loaded.is_error);
    assert!(loaded.content.starts_with("Skill dataviz (base directory for its files: "));
    assert!(loaded.content.contains("Do the dataviz thing.") && loaded.content.ends_with("Arguments: bar chart"));
    assert!(!loaded.content.contains("description:"), "the frontmatter stays behind");
    assert!(preloaded(&found, "/missing", &workspace).is_error);
    let tool = tool(found).expect("Skill ships");
    assert!(tool.script().is_some() && tool.skills().iter().any(|skill| skill.name == "dataviz"));
    assert_eq!(tool.summary(&json!({ "skill": "/dataviz" })), "dataviz");
}

#[test]
fn a_skill_a_hook_wrote_loads_its_own_body_even_over_a_file() {
    let script = FoundSkill {
        name: "review".into(),
        description: "Review".into(),
        file: "/nowhere/review/SKILL.js".into(),
        model_invocation: true,
        trusted: true,
        body: Some("Use the ACME checklist.".into()),
    };
    let inline = FoundSkill {
        name: "deploy".into(),
        description: "Ship it".into(),
        file: PathBuf::new(),
        model_invocation: true,
        trusted: false,
        body: Some("Run make deploy for $ARGUMENTS.".into()),
    };
    let workspace = Workspace::new("/");

    let deploy = load_for(&inline, "staging", &workspace);
    assert!(!deploy.is_error, "{}", deploy.content);
    assert_eq!(deploy.content, "Skill deploy\n\nRun make deploy for staging.\n\nArguments: staging");

    let review = load_for(&script, "", &workspace);
    assert_eq!(
        (review.is_error, review.content.as_str()),
        (false, "Skill review (base directory for its files: /nowhere/review)\n\nUse the ACME checklist.")
    );
}
