#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use agent_engine::tools::{Workspace, skill};

const TIDY: &str = "---\nname: tidy\ndescription: Tidies what {{NAME}} left\n---\nTidy as {{NAME}}. $ARGUMENTS";

#[test]
fn an_agent_finds_reads_and_loads_the_skills_of_an_installed_package() {
    let (home, package, project) =
        (tempfile::tempdir().expect("home"), tempfile::tempdir().expect("package"), tempfile::tempdir().expect("project"));
    let tidy = package.path().join("skills").join("tidy");
    std::fs::create_dir_all(&tidy).expect("skill");
    std::fs::write(tidy.join("SKILL.md"), TIDY).expect("written");
    std::fs::write(tidy.join("notes.md"), "notes").expect("notes");
    content::use_folder(home.path().to_path_buf()).expect("folder");
    content::use_links(vec![package.path().canonicalize().expect("package")]).expect("links");

    let folder = domain::Folder { cwd: project.path(), extensions: None };
    let found = skill::discover(folder, None);
    let tidy_found = found.iter().find(|one| one.name == "tidy").expect("found");
    assert_eq!(tidy_found.description, format!("Tidies what {} left", brand::NAME));
    assert!(tidy_found.trusted);

    let workspace = Workspace::new(project.path().to_path_buf());
    let loaded = skill::preloaded(&found, "tidy", &workspace);
    assert!(!loaded.is_error, "{}", loaded.content);
    assert!(loaded.content.contains(&format!("Tidy as {}.", brand::NAME)), "{}", loaded.content);
    assert!(workspace.may_read(&tidy.join("notes.md")), "the files of the skill can be read");
    assert!(!workspace.may_read(&package.path().join("package.json")), "the rest of the package is not");
}
