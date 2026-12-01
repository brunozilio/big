use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use agent_engine::tools::{self, Workspace};
use serde_json::Value;
use store::{Application, Binding, Repository, Store};

pub const ADD_REPOSITORY: &str = domain::ToolName::AddRepository.as_str();

pub fn id_of(input: &Value) -> Option<String> {
    input["application"]["id"].as_str().filter(|id| !id.is_empty()).map(str::to_owned)
}

pub fn group_of(input: &Value) -> Option<String> {
    input["inGroup"].as_str().filter(|group| !group.is_empty()).map(str::to_owned)
}

pub fn of_group(store: &Store, group: &str) -> Vec<Application> {
    let owned =
        |application: &Application| store.owns(store::ownership::APPLICATION, &application.id, group).unwrap_or(false);
    store.applications().unwrap_or_default().into_iter().filter(owned).collect()
}

pub const TARGETED: &str = domain::workflow::TARGETED;

fn targeted(input: &Value) -> Option<Vec<&str>> {
    let ids: Vec<&str> = input[TARGETED].as_array()?.iter().filter_map(Value::as_str).collect();
    (!ids.is_empty()).then_some(ids)
}

fn stored(store: &Store, input: &Value, narrowed: bool) -> Option<Application> {
    let mut application = id_of(input).and_then(|id| store.application(&id).ok().flatten())?;
    if let Some(ids) = targeted(input).filter(|_| narrowed) {
        application.repositories.retain(|repository| ids.contains(&repository.id.as_str()));
    }
    Some(application)
}

fn with_repositories(input: &Value, application: Option<Application>) -> Value {
    let Some(application) = application else { return input.clone() };
    let Ok(repositories) = serde_json::to_value(&application.repositories) else { return input.clone() };
    let mut input = input.clone();
    input["application"]["repositories"] = repositories;
    input
}

pub fn live(store: &Store, input: &Value) -> Value {
    with_repositories(input, stored(store, input, true))
}

pub fn whole(store: &Store, input: &Value) -> Value {
    with_repositories(input, stored(store, input, false))
}

pub fn current(store: &Store, input: &Value) -> Value {
    stored(store, input, true).map_or(Value::Null, |application| crate::provenance::snapshot(store, &application))
}

pub fn environment(store: &Store, input: &Value) -> Vec<(String, String)> {
    let found = id_of(input).and_then(|id| store.application(&id).ok().flatten());
    found.map(|application| application.env.into_iter().collect()).unwrap_or_default()
}

pub type Joined = Arc<dyn Fn(&str) + Send + Sync>;

pub type Kept<'a> = (&'a Arc<Store>, Option<std::path::PathBuf>);

pub fn offer(client: u64, (store, data): Kept<'_>, application: String, joined: Option<Joined>) {
    let store = Arc::clone(store);
    tools::hosted::offer(
        client,
        ADD_REPOSITORY,
        Arc::new(move |input, workspace| {
            let (text, repository) = save(&store, (&application, data.as_deref()), input, workspace)?;
            if let (Some(joined), Some(repository)) = (&joined, repository) {
                joined(&repository);
            }
            Ok(Value::String(text))
        }),
    );
}

pub fn is_targeted(input: &Value) -> bool {
    targeted(input).is_some()
}

pub fn joining(shared: &Arc<crate::shared::Shared>, item: &domain::workflow::ItemId) -> Joined {
    let shared = Arc::downgrade(shared);
    let (item, fence) = (item.clone(), store::fence::current());
    Arc::new(move |repository: &str| {
        let Some(shared) = shared.upgrade() else { return };
        let event = domain::workflow::WorkflowEvent::Scoped { repository: repository.to_owned() };
        let joined = || shared.append_open(&item, &[event], || {});
        if let Err(error) = store::fence::inside(fence.clone(), joined) {
            tracing::warn!(%error, %item, "the repository could not join the item's scope");
        }
    })
}

#[derive(Debug, Default)]
struct Wanted {
    directory: String,
    repo: Option<String>,
    kind: Option<String>,
    read_only: Option<bool>,
    fields: BTreeMap<String, Value>,
}

const OWN: [&str; 4] = ["directory", "repo", "kind", "readOnly"];

fn text(input: &Value, name: &str) -> Option<String> {
    input[name].as_str().map(str::trim).map(str::to_owned)
}

fn fields(input: &Value) -> Result<BTreeMap<String, Value>, String> {
    let declared = crate::kinds::fields(domain::Language::English);
    let mut found = BTreeMap::new();
    for (name, value) in input.as_object().into_iter().flatten().filter(|(name, _)| !OWN.contains(&name.as_str())) {
        let kept = crate::kinds::normalized(&declared, name, value)?;
        found.insert(name.clone(), kept.unwrap_or(Value::Null));
    }
    Ok(found)
}

fn wanted(input: &Value, workspace: &Workspace) -> Result<Wanted, String> {
    let directory = text(input, "directory").filter(|dir| !dir.is_empty()).ok_or("Give the repository `directory`.")?;
    let directory = workspace.resolve(&directory);
    if !directory.is_dir() {
        return Err(format!("{} is not a folder.", directory.display()));
    }
    Ok(Wanted {
        directory: directory.to_string_lossy().into_owned(),
        repo: text(input, "repo").filter(|repo| !repo.is_empty()),
        kind: text(input, "kind").filter(|kind| !kind.is_empty()),
        read_only: input["readOnly"].as_bool(),
        fields: fields(input)?,
    })
}

fn connection(application: &Application) -> Option<String> {
    let capability = crate::kinds::named();
    application.repositories.iter().find_map(|repository| repository.bound(&capability).map(|bound| bound.connection.clone()))
}

fn original(application: &Application, directory: &str) -> Option<String> {
    let path = std::path::Path::new(directory);
    let name = path.file_name()?.to_str()?;
    if path.parent()?.file_name()? != "worktrees" {
        return None;
    }
    let mine = |repository: &&Repository| name.ends_with(&format!("--{}", crate::git::folder_for(&repository.id)));
    application.repositories.iter().find(mine).map(|repository| repository.directory.clone())
}

fn as_recorded(application: &Application, data: &std::path::Path, directory: &str) -> Option<String> {
    let name = crate::places::names::named(data, std::path::Path::new(directory))?;
    let same = |known: &&Repository| {
        let folder = std::path::Path::new(&known.directory);
        crate::places::names::clone_of(folder, &known.id).is_some_and(|known| known == name)
            || name.ends_with(&format!("/{}", known.id))
    };
    application.repositories.iter().find(same).map(|known| known.directory.clone())
}

fn apply(application: &mut Application, mut wanted: Wanted) -> bool {
    if let Some(directory) = original(application, &wanted.directory) {
        wanted.directory = directory;
    }
    let connection = connection(application);
    let at = application.repositories.iter().position(|repository| repository.directory == wanted.directory);
    let added = at.is_none();
    let index = at.unwrap_or_else(|| {
        let id = uuid::Uuid::new_v4().simple().to_string();
        application.repositories.push(Repository { id, directory: wanted.directory.clone(), ..Repository::default() });
        application.repositories.len() - 1
    });
    let Some(repository) = application.repositories.get_mut(index) else { return added };
    let capability = crate::kinds::named();
    if let Some(repo) = wanted.repo.filter(|_| !capability.is_empty()) {
        let connection = repository.bound(&capability).map(|bound| bound.connection.clone()).or(connection);
        if let Some(connection) = connection {
            repository.bindings.insert(capability, Binding::new(&connection, &repo));
        }
    }
    if let Some(kind) = wanted.kind {
        repository.kind = kind;
    }
    for (name, value) in wanted.fields {
        if value.is_null() {
            repository.fields.remove(&name);
        } else {
            repository.fields.insert(name, value);
        }
    }
    if wanted.read_only == Some(true) {
        repository.read_only = true;
    }
    added
}

const KEPT_READ_ONLY: &str = "is read only, and only the person can make it writable, in the application's \
     settings; leave out `readOnly` to update its other fields.";

fn unlocks(application: &Application, wanted: &Wanted, directory: &str) -> Option<String> {
    let locked =
        application.repositories.iter().any(|repository| repository.directory == directory && repository.read_only);
    (locked && wanted.read_only == Some(false)).then(|| format!("{directory} {KEPT_READ_ONLY}"))
}

fn described(application: &Application, directory: &str, added: bool) -> String {
    let verb = if added { "Added" } else { "Updated" };
    let mut text = format!("{verb} {directory} in the application {}.", application.name);
    let found = application.repositories.iter().find(|repository| repository.directory == directory);
    if let Some(repository) = found {
        for (name, value) in &repository.fields {
            let shown = match value {
                Value::Array(listed) => listed.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
                Value::String(line) => line.clone(),
                other => other.to_string(),
            };
            if !shown.is_empty() {
                let _ = write!(text, "\n{name}: {shown}");
            }
        }
        if repository.read_only {
            text.push_str("\nRead only: later steps consult it and never edit, branch, commit or push in it.");
        }
    }
    text.push_str(
        "\nThe next steps of this task already get a worktree of it; in this step, work in the folder itself.",
    );
    text
}

fn within_area(
    data: Option<&std::path::Path>,
    owner: &str,
    application: &Application,
    directory: &str,
) -> Result<(), String> {
    let folder = std::path::Path::new(directory);
    let known = application.repositories.iter().any(|repository| repository.directory == directory)
        || original(application, directory).is_some();
    let allowed = data.is_some_and(|data| crate::area::allowed(data, owner, folder)) || !crate::area::enforced();
    if known || allowed {
        return Ok(());
    }
    Err(format!("{directory} is outside the workspaces of this application."))
}

fn save(
    store: &Store,
    (application, data): (&str, Option<&std::path::Path>),
    input: &Value,
    workspace: &Workspace,
) -> Result<(String, Option<String>), String> {
    let mut wanted = wanted(input, workspace)?;
    let found = store.application(application).map_err(|error| error.to_string())?;
    let mut application = found.ok_or("The application of this task no longer exists.")?;
    let owner = store.owner_of(store::ownership::APPLICATION, &application.id).map_err(|error| error.to_string())?;
    within_area(data, &owner, &application, &wanted.directory)?;
    if let Some(known) = data.and_then(|data| as_recorded(&application, data, &wanted.directory)) {
        wanted.directory = known;
    }
    let directory = original(&application, &wanted.directory).unwrap_or_else(|| wanted.directory.clone());
    if let Some(refused) = unlocks(&application, &wanted, &directory) {
        return Err(refused);
    }
    let added = apply(&mut application, wanted);
    store.save_application(&application).map_err(|error| error.to_string())?;
    let saved = application.repositories.iter().find(|repository| repository.directory == directory);
    let id = saved.map(|repository| repository.id.clone());
    Ok((described(&application, &directory, added), id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_s_worktree_updates_the_repository_it_was_made_from() {
        let mut application = Application {
            repositories: vec![Repository {
                id: "565e".into(),
                directory: "/code/demo".into(),
                ..Repository::default()
            }],
            ..Application::default()
        };
        let worktree = "/data/worktrees/big_92ec--565e";
        let wanted = Wanted {
            directory: worktree.into(),
            kind: Some("tests".into()),
            fields: BTreeMap::from([("run".into(), serde_json::json!(["npm start"]))]),
            ..Wanted::default()
        };

        let added = apply(&mut application, wanted);

        assert!(!added);
        assert_eq!(application.repositories.len(), 1);
        assert_eq!(application.repositories[0].directory, "/code/demo");
        assert_eq!(application.repositories[0].lines("run"), ["npm start"]);
        assert_eq!(application.repositories[0].kind, "tests");
    }

    #[test]
    fn the_agent_can_mark_a_repository_read_only_but_never_make_it_writable_again() {
        let mut application = Application {
            repositories: vec![Repository { id: "cfg".into(), directory: "/code/cfg".into(), ..Repository::default() }],
            ..Application::default()
        };
        let locking = Wanted { directory: "/code/cfg".into(), read_only: Some(true), ..Wanted::default() };
        assert!(unlocks(&application, &locking, "/code/cfg").is_none());
        apply(&mut application, locking);
        assert!(application.repositories[0].read_only);
        assert!(described(&application, "/code/cfg", false).contains("Read only"));
        let unlocking = Wanted { directory: "/code/cfg".into(), read_only: Some(false), ..Wanted::default() };
        assert!(unlocks(&application, &unlocking, "/code/cfg").is_some_and(|why| why.contains("only the person")));
        let other = Wanted { directory: "/code/cfg".into(), fields: BTreeMap::from([("run".into(), serde_json::json!(["make"]))]), ..Wanted::default() };
        assert!(unlocks(&application, &other, "/code/cfg").is_none());
        apply(&mut application, other);
        assert!(application.repositories[0].read_only);
    }
}
