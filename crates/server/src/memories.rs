use std::path::{Path, PathBuf};
use std::sync::Arc;

use app::api::memory::MemoryListing;
use app::{ApplicationOf, ApplicationRef, MemoryShelf};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::Response;
use domain::principal::Principal;
use domain::{MemoryEdit, MemoryId};
use serde::Deserialize;
use serde_json::{Value, json};
use store::{Application, Store};

use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::scope::viewer_of;
use crate::state::{Ctx, Shared};

#[derive(Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
enum Shelf {
    Repository { directory: String },
    Application { id: String },
    Global,
}

#[derive(Deserialize)]
struct Change {
    shelf: Shelf,
    edit: MemoryEdit,
}

#[derive(Deserialize)]
struct Move {
    from: Shelf,
    id: MemoryId,
    to: Shelf,
}

fn same_folder(repository: &store::Repository, checkout: &Path) -> bool {
    use orchestrator::places::names::clone_of;
    let directory = Path::new(repository.directory.trim_end_matches('/'));
    let managed = || clone_of(directory, &repository.id).zip(clone_of(checkout, &repository.id));
    directory == checkout || managed().is_some_and(|(one, other)| one == other)
}

pub fn applications(store: Arc<Store>) -> ApplicationOf {
    Arc::new(move |checkout: &Path| {
        let applications = store.applications().ok()?;
        let owner =
            applications.into_iter().find(|it| it.repositories.iter().any(|r| same_folder(r, checkout)))?;
        Some(ApplicationRef { id: owner.id, name: owner.name })
    })
}

fn unknown() -> ApiError {
    ApiError::missing(said(
        "There is no such memory shelf: name a repository or an application you added, or the global memory.",
        "No existe ese lugar de memoria: nombra un repositorio o una aplicación registrada, o la memoria global.",
        "Esse lugar de memória não existe: indique um repositório ou uma aplicação cadastrada, ou a memória global.",
    ))
}

fn within_area(shared: &Shared, application: &mut Application) -> ApiResult<()> {
    if !orchestrator::area::enforced() {
        return Ok(());
    }
    let owner = shared.backend.store.owner_of(store::ownership::APPLICATION, &application.id)?;
    application.repositories.retain(|repository| {
        let directory = Path::new(&repository.directory);
        orchestrator::area::holds(&shared.backend.data, &owner, directory)
            || orchestrator::area::elsewhere(&owner, &repository.id, directory)
    });
    Ok(())
}

fn visible(shared: &Shared, person: &Principal) -> ApiResult<Vec<Application>> {
    let mut found = crate::applications::reached(shared, person)?;
    found.iter_mut().try_for_each(|application| within_area(shared, application))?;
    Ok(found)
}

fn checked(applications: &[Application], shelf: Shelf) -> ApiResult<MemoryShelf> {
    let known = match &shelf {
        Shelf::Global => true,
        Shelf::Application { id } => applications.iter().any(|it| &it.id == id),
        Shelf::Repository { directory } => {
            applications.iter().flat_map(|it| &it.repositories).any(|r| &r.directory == directory)
        }
    };
    if !known {
        return Err(unknown());
    }
    Ok(match shelf {
        Shelf::Global => MemoryShelf::Global,
        Shelf::Application { id } => MemoryShelf::Application(id),
        Shelf::Repository { directory } => MemoryShelf::Repository(PathBuf::from(directory)),
    })
}

fn kept(listing: &MemoryListing) -> Value {
    json!({ "memories": listing.memories, "forgotten": listing.forgotten })
}

fn application(client: &app::Client, application: &Application, reach: &[String]) -> Value {
    let repositories: Vec<Value> = application
        .repositories
        .iter()
        .filter(|repository| !repository.directory.is_empty())
        .map(|repository| {
            let directory = PathBuf::from(&repository.directory);
            let mut listed = kept(&client.memory_shelf(&MemoryShelf::Repository(directory.clone()), reach));
            listed["directory"] = json!(repository.directory);
            listed["team"] = json!(client.team_memories(&directory));
            listed
        })
        .collect();
    let mut listed = kept(&client.memory_shelf(&MemoryShelf::Application(application.id.clone()), reach));
    listed["id"] = json!(application.id);
    listed["name"] = json!(application.name);
    listed["repositories"] = json!(repositories);
    listed
}

struct Seen<'a> {
    client: &'a app::Client,
    applications: Vec<Application>,
    reach: Vec<String>,
}

impl<'a> Seen<'a> {
    fn by(shared: &'a Shared, person: &Principal) -> ApiResult<Seen<'a>> {
        let reach = viewer_of(shared, Some(person.owner()))?.reach;
        Ok(Seen { client: &shared.backend.client, applications: visible(shared, person)?, reach })
    }

    fn shelf(&self, shelf: &MemoryShelf) -> MemoryListing {
        self.client.memory_shelf(shelf, &self.reach)
    }

    fn tree(&self) -> Value {
        let listed: Vec<Value> = self.applications.iter().map(|it| application(self.client, it, &self.reach)).collect();
        json!({ "global": kept(&self.shelf(&MemoryShelf::Global)), "applications": listed })
    }
}

fn scoped(edit: MemoryEdit, shelf: &app::api::memory::MemoryListing) -> ApiResult<Vec<MemoryEdit>> {
    if let MemoryEdit::PurgeSource { source } = &edit {
        return Ok(shelf
            .memories
            .iter()
            .chain(shelf.forgotten.iter().map(|gone| &gone.memory))
            .filter(|memory| memory.lineage.as_ref().is_some_and(|lineage| lineage.names(source)))
            .map(|memory| MemoryEdit::Purge { id: memory.id })
            .collect());
    }
    if let Some(id) = edit.named() {
        ensure_visible(id, shelf)?;
    }
    Ok(vec![edit])
}

fn ensure_visible(id: MemoryId, shelf: &app::api::memory::MemoryListing) -> ApiResult<()> {
    let found =
        shelf.memories.iter().chain(shelf.forgotten.iter().map(|gone| &gone.memory)).any(|memory| memory.id == id);
    if found { Ok(()) } else { Err(unknown()) }
}

fn parsed<T: for<'de> Deserialize<'de>>(body: Value) -> ApiResult<T> {
    serde_json::from_value(body).map_err(|_| {
        ApiError::bad(said(
            "Send the shelf ({ scope: repository | application | global }) and what to do with the memory.",
            "Envía el lugar ({ scope: repository | application | global }) y qué hacer con la memoria.",
            "Envie o lugar ({ scope: repository | application | global }) e o que fazer com a memória.",
        ))
    })
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    Ok(reply(Seen::by(&ctx, &person)?.tree()))
}

pub async fn edit(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let change: Change = parsed(body)?;
    let seen = Seen::by(&ctx, &person)?;
    let shelf = checked(&seen.applications, change.shelf)?;
    let listing = seen.shelf(&shelf);
    for edit in scoped(change.edit, &listing)? {
        ctx.backend.client.edit_memory(&shelf, edit, Some(person.owner().to_owned())).map_err(ApiError::failed)?;
    }
    Ok(reply(seen.tree()))
}

pub async fn moved(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(body): Json<Value>,
) -> ApiResult<Response> {
    let wanted: Move = parsed(body)?;
    let seen = Seen::by(&ctx, &person)?;
    let from = checked(&seen.applications, wanted.from)?;
    let to = checked(&seen.applications, wanted.to)?;
    ensure_visible(wanted.id, &seen.shelf(&from))?;
    ctx.backend.client.move_memory(&from, wanted.id, &to).map_err(ApiError::bad)?;
    Ok(reply(seen.tree()))
}

#[cfg(test)]
mod tests {
    use store::Repository;

    use super::*;

    fn store() -> Arc<Store> {
        let store = Store::in_memory(0).expect("store");
        let repository = Repository { directory: "/work/rocket".into(), ..Repository::default() };
        let application = Application {
            id: "a".into(),
            name: "Rocket".into(),
            repositories: vec![repository],
            ..Application::default()
        };
        store.save_application(&application).expect("save");
        Arc::new(store)
    }

    #[test]
    fn only_shelves_the_user_added_can_be_read_or_changed() {
        let known = store().applications().expect("applications");
        let shelf = |body: Value| checked(&known, serde_json::from_value(body).expect("shelf"));
        assert_eq!(shelf(json!({ "scope": "global" })).ok(), Some(MemoryShelf::Global));
        assert_eq!(
            shelf(json!({ "scope": "application", "id": "a" })).ok(),
            Some(MemoryShelf::Application("a".into()))
        );
        let rocket = shelf(json!({ "scope": "repository", "directory": "/work/rocket" })).ok();
        assert_eq!(rocket, Some(MemoryShelf::Repository("/work/rocket".into())));
        assert!(shelf(json!({ "scope": "repository", "directory": "/etc" })).is_err());
        assert!(shelf(json!({ "scope": "application", "id": "b" })).is_err());
    }

    #[test]
    fn a_repository_belongs_to_the_application_that_lists_its_folder() {
        let of = applications(store());
        assert_eq!(of(Path::new("/work/rocket")).map(|it| it.name), Some("Rocket".into()));
        assert_eq!(of(Path::new("/work/other")), None);
    }

    #[test]
    fn purging_a_source_takes_what_came_from_it_and_is_visible() {
        let memory = |id: u32, sources: &[&str]| {
            let lineage = json!({ "trust": "external", "sources": sources });
            let memory = json!({ "id": id, "kind": "semantic", "text": "x", "created": 0, "origin": "Mail", "author": "agent", "lineage": lineage });
            serde_json::from_value::<domain::Memory>(memory).expect("memory")
        };
        let shelf = MemoryListing {
            memories: vec![memory(1, &["Mail"]), memory(2, &["Wiki"]), memory(3, &["Wiki", "Mail"])],
            forgotten: Vec::new(),
            path: PathBuf::new(),
        };
        let edits = scoped(MemoryEdit::PurgeSource { source: "Mail".into() }, &shelf).unwrap_or_default();
        let purge = |id| MemoryEdit::Purge { id: MemoryId(id) };
        assert_eq!(edits, [purge(1), purge(3)]);
        assert!(scoped(purge(9), &shelf).is_err(), "a memory out of reach is not purged");
    }

    #[test]
    fn a_change_names_its_shelf_and_what_to_do() {
        let change: Change =
            parsed(json!({ "shelf": { "scope": "global" }, "edit": { "op": "forget", "id": 3 } })).expect("change");
        assert!(matches!(change.shelf, Shelf::Global));
        assert_eq!(change.edit, MemoryEdit::Forget { id: MemoryId(3) });
        let purge: Change =
            parsed(json!({ "shelf": { "scope": "global" }, "edit": { "op": "purge", "id": 3 } })).expect("purge");
        assert_eq!(purge.edit, MemoryEdit::Purge { id: MemoryId(3) });
        let every = json!({ "shelf": { "scope": "global" }, "edit": { "op": "purge_source", "source": "Mail" } });
        let every: Change = parsed(every).expect("purge source");
        assert_eq!(every.edit, MemoryEdit::PurgeSource { source: "Mail".into() });
    }
}
