use std::path::{Path, PathBuf};

use domain::mcp_config::is_free_name;

use super::ServerSpec;
use crate::tools::script_tool::{Origin, ScriptGrants};

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpSources {
    pub home: Option<PathBuf>,
}

pub fn configured(cwd: &Path, sources: &McpSources) -> Vec<ServerSpec> {
    let gate = crate::scope::Scope::at(cwd, sources.home.as_deref());
    let scripts_in = |root: &Path, origin: Origin| {
        let folder = root.join(brand::DIR).join("mcp");
        if !gate.honours(&folder) {
            return Vec::new();
        }
        let granted = super::script_server::Granted { access: ScriptGrants::default().of(origin), origin };
        super::script_server::found(&folder, cwd, &granted)
    };
    let project = scripts_in(cwd, Origin::Project);
    let user = sources.home.as_ref().map(|home| scripts_in(home, Origin::Owner)).unwrap_or_default();
    let mut found: Vec<ServerSpec> = Vec::new();
    for server in project.into_iter().chain(user) {
        if is_free_name(server.name()) && !found.iter().any(|known| known.name() == server.name()) {
            found.push(server);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn the_project_s_script_server_wins_its_name_and_reserved_names_never_start() {
        let home = tempfile::tempdir().expect("home");
        let repo = tempfile::tempdir().expect("repo");
        let server = "export default { tools: {} };";
        for name in ["board", "meter", concat!(brand::command!(), "_memory")] {
            write(repo.path().join(brand::DIR).join("mcp").join(format!("{name}.js")), server);
        }
        for name in ["board", "notes"] {
            write(home.path().join(brand::DIR).join("mcp").join(format!("{name}.js")), server);
        }
        let sources = McpSources { home: Some(home.path().to_path_buf()) };
        let found: Vec<(String, Origin)> = configured(repo.path(), &sources)
            .into_iter()
            .filter_map(|server| match server {
                ServerSpec::Script { name, origin, .. } => Some((name, origin)),
                _ => None,
            })
            .collect();
        let expected = [("board", Origin::Project), ("meter", Origin::Project), ("notes", Origin::Owner)];
        assert_eq!(found, expected.map(|(name, origin)| (name.to_owned(), origin)));
    }

    #[test]
    fn a_project_s_script_server_gets_the_project_s_script_access_and_the_user_s_gets_the_owner_s() {
        use crate::tools::script_tool::ScriptAccess;
        let home = tempfile::tempdir().expect("home");
        let repo = tempfile::tempdir().expect("repo");
        let server = "export default { tools: {} };";
        write(repo.path().join(concat!(brand::dir!(), "/mcp/theirs.js")), server);
        write(home.path().join(concat!(brand::dir!(), "/mcp/mine.js")), server);
        let sources = McpSources { home: Some(home.path().to_path_buf()) };
        let granted: Vec<(String, ScriptAccess, Origin)> = configured(repo.path(), &sources)
            .into_iter()
            .filter_map(|server| match server {
                ServerSpec::Script { name, access, origin, .. } => Some((name, access, origin)),
                _ => None,
            })
            .collect();
        assert_eq!(
            granted,
            [
                ("theirs".to_owned(), ScriptAccess::none(), Origin::Project),
                ("mine".to_owned(), ScriptAccess::default(), Origin::Owner),
            ]
        );
    }
}
