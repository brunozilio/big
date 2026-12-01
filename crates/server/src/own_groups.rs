use axum::Extension;
use axum::extract::State;
use axum::response::Response;
use domain::principal::Principal;
use domain::tenancy::Owner;
use serde_json::{Value, json};
use store::directory_pages::{GroupsIn, Search};

use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::{Ctx, Shared};

fn groups(shared: &Shared, person: &Principal) -> ApiResult<Vec<store::groups::Group>> {
    let store = &shared.backend.store;
    let within = GroupsIn::Of(person.user.as_str());
    let (mut found, mut after) = (Vec::new(), None);
    loop {
        let limit =
            store::directory_pages::limit_of(None, brand::directory::PAGE.get(), brand::directory::MOST_PAGE.get());
        let page = store.groups_page(within, &Search { text: String::new(), after, limit })?;
        found.extend(page.items);
        after = page.next;
        if after.is_none() {
            return Ok(found);
        }
    }
}

pub fn chosen(shared: &Shared, person: &Principal, body: &Value) -> ApiResult<Option<String>> {
    let Some(group) = body["inGroup"].as_str().filter(|group| !group.is_empty()) else { return Ok(None) };
    let member = |group: &str| -> ApiResult<bool> {
        Ok(shared.backend.store.memberships_of(&person.user)?.iter().any(|held| held.group == group))
    };
    let known = match Owner::parse(group) {
        Some(Owner::Group(group)) => member(&group)?,
        _ => group == person.owner(),
    };
    if known {
        return Ok(Some(group.to_owned()));
    }
    Err(ApiError::bad(said("You are not in that group.", "No estás en ese grupo.", "Você não está nesse grupo.")))
}

pub async fn list(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    let access = crate::scope::access_of(&ctx, &person)?;
    let shown = |group: store::groups::Group| {
        let logo = crate::group_logo::route(&group);
        let owner = Owner::Group(group.id);
        json!({ "id": owner.key(), "name": group.name, "logo": logo, "manages": access.can_manage(&owner) })
    };
    let mut groups: Vec<Value> = groups(&ctx, &person)?.into_iter().map(shown).collect();
    let personal = said("Personal", "Personal", "Pessoal").in_language(ctx.language());
    groups.push(json!({ "id": person.owner(), "name": personal, "personal": true, "manages": true }));
    Ok(reply(groups))
}
