#[cfg(test)]
mod types;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use domain::model_roles::Tiers;

pub const FILE: &str = content::declarations::MODEL_TIERS;
const EXPORT: &str = "tiers";

pub fn current() -> Arc<Tiers> {
    let listed = Tiers::read(&content::value(FILE, EXPORT).unwrap_or_default());
    let layers = content::layer_values(FILE, EXPORT);
    let tiers = Arc::new(listed.inheriting(layers.iter().map(Tiers::read)));
    logged_once(&problems(&tiers));
    Tiers::declare(Arc::clone(&tiers));
    tiers
}

pub fn problems(tiers: &Tiers) -> Vec<String> {
    tiers.unknown_purposes().into_iter().map(|(tier, word)| unknown(tier, word)).collect()
}

fn unknown(tier: &str, word: &str) -> String {
    let known = domain::model_roles::purposes().collect::<Vec<_>>().join(", ");
    format!("{FILE}: the tier {tier} names the purpose {word}, which does not exist, ignored; purposes: {known}")
}

fn logged_once(problems: &[String]) -> usize {
    static TOLD: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let Ok(mut told) = TOLD.get_or_init(Mutex::default).lock() else { return 0 };
    let fresh: Vec<&String> = problems.iter().filter(|problem| told.insert((*problem).clone())).collect();
    for problem in &fresh {
        tracing::warn!(%problem, "a configuration value is left out");
    }
    fresh.len()
}

#[cfg(any(test, feature = "test-support"))]
pub fn read_from(folder: std::path::PathBuf) -> Result<(), std::path::PathBuf> {
    content::use_folder(folder)
}

#[cfg(test)]
mod tests {
    use domain::PermissionMode;
    use domain::model_roles::Purpose;

    fn mine(source: &str) -> std::sync::Arc<domain::model_roles::Tiers> {
        let folder = Box::leak(Box::new(tempfile::tempdir().expect("folder")));
        let file = folder.path().join(super::FILE);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(file, source).expect("tiers");
        assert_eq!(super::read_from(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
        super::current()
    }

    #[test]
    fn a_problem_is_logged_once() {
        let problem = "a tier names a purpose that does not exist (logged once)".to_owned();
        assert_eq!(super::logged_once(std::slice::from_ref(&problem)), 1);
        assert_eq!(super::logged_once(&[problem]), 0, "told already");
    }

    #[test]
    fn an_older_copy_of_the_file_takes_its_purposes_from_the_shipped_one() {
        let tiers = mine(
            r#"export const tiers = [{ name: "main", session: true }, { name: "plan" }, { name: "explore", fallback: "small" }, { name: "small" }, { name: "mine" }];"#,
        );
        let serves = |purpose| tiers.serving(purpose).map(|spec| spec.name.as_str());
        assert_eq!(serves(Purpose::Background), Some("small"));
        assert_eq!(serves(Purpose::Mode(PermissionMode::Plan)), Some("plan"));
        assert_eq!(serves(Purpose::Agent("Explore")), Some("explore"));
        assert_eq!(tiers.all().len(), 5);
    }

    #[test]
    fn a_copy_that_declares_its_own_purposes_takes_none_from_the_shipped_one() {
        let tiers = mine(r#"export const tiers = [{ name: "think", modes: ["plan"] }, { name: "small" }];"#);
        assert_eq!(tiers.serving(Purpose::Mode(PermissionMode::Plan)).map(|spec| spec.name.as_str()), Some("think"));
        assert!(tiers.background().is_none() && tiers.serving(Purpose::Agent("Explore")).is_none());
    }

    #[test]
    fn the_shipped_content_declares_the_four_tiers_with_main_as_the_session_s_model() {
        let tiers = super::current();
        let names: Vec<&str> = tiers.all().iter().map(|spec| spec.name.as_str()).collect();
        assert_eq!(names, ["main", "plan", "explore", "small"]);
        assert!(tiers.find("main").is_some_and(|spec| spec.session));
        assert_eq!(tiers.find("explore").and_then(|spec| spec.fallback.as_deref()), Some("small"));
        let weights = names.iter().map(|name| tiers.weight(name));
        assert_eq!(weights.collect::<Vec<_>>(), [None, None, Some("light"), Some("light")]);
        assert!(tiers.all().iter().all(|spec| !spec.about.is_empty()));
        let serves = |purpose| tiers.serving(purpose).map(|spec| spec.name.as_str());
        assert_eq!(serves(Purpose::Background), Some("small"));
        assert_eq!(serves(Purpose::Mode(PermissionMode::Plan)), Some("plan"));
        assert_eq!([PermissionMode::Auto, PermissionMode::Ask].map(|mode| serves(Purpose::Mode(mode))), [None, None]);
        assert_eq!(["Plan", "Explore", "other"].map(|agent| serves(Purpose::Agent(agent))), [Some("plan"), Some("explore"), None]);
        assert_eq!(
            domain::model_roles::ModelRole::parse("small").map(|role| role.name().to_owned()),
            Some("small".into())
        );
    }
}
