use axum::http::{Method, StatusCode};
use domain::principal::{Principal, UserId};
use connectors::ownership::{Holder, PersonalAccounts, SignInPolicy, may_connect};
use domain::tenancy::{Access, Owner};
use domain::workflow::ItemId;
use store::ownership::{APPLICATION, CONNECTION, SESSION};

use crate::auth::settings::{self, Mode};
use crate::error::{ApiError, ApiResult, Spoken, said};
use crate::roles::Grant;
use crate::state::Shared;

pub fn shared_mode() -> bool {
    settings::mode() == Mode::Shared
}

pub fn sign_in_policy() -> SignInPolicy {
    SignInPolicy::configured_for(shared_mode())
}

pub fn ai_sign_in_policy() -> SignInPolicy {
    if shared_mode() {
        SignInPolicy::parse(brand::llm::SHARED_SIGN_IN.get(), brand::llm::SHARED_SIGN_IN_ANY.get())
    } else {
        SignInPolicy::open()
    }
}

const CLAIMED_KEY: &str = "auth.claimed_admins";

fn claimed(store: &store::Store) -> store::Result<Vec<String>> {
    let kept = store.preference(CLAIMED_KEY)?.map(serde_json::from_value).transpose()?;
    Ok(kept.unwrap_or_default())
}

pub fn claim_admin(store: &store::Store, wanted: &Principal, hash: &str, now: i64) -> ApiResult<Option<Principal>> {
    let configured = configured_admins();
    let first = store::FirstAdmin { key: CLAIMED_KEY, configured: &configured, wanted, hash, now };
    Ok(store.claim_first_admin(first)?)
}

pub fn configured_admins() -> Vec<String> {
    settings::domains_of(brand::auth::ADMINS.get())
}

pub fn admins(store: &store::Store) -> store::Result<Vec<String>> {
    let mut all = configured_admins();
    for login in claimed(store)? {
        if !all.contains(&login) {
            all.push(login);
        }
    }
    Ok(all)
}

pub fn listed_admin(store: &store::Store, email: &str) -> bool {
    if configured_admins().iter().any(|admin| admin == email) {
        return true;
    }
    claimed(store).map(|claimed| claimed.iter().any(|admin| admin == email)).unwrap_or_else(|error| {
        tracing::warn!(%error, "the administrators could not be read");
        false
    })
}

pub fn is_admin(shared: &Shared, person: &Principal) -> bool {
    !shared_mode() || crate::roles::standing(shared, person).grants.has(Grant::Admin)
}

pub fn item_owner(shared: &Shared, id: &str) -> ApiResult<Option<String>> {
    let item = shared.backend.orchestrator.item(&ItemId::from(id))?;
    Ok(item.map(|item| orchestrator::owners::of(&shared.backend.store, &item)))
}

pub fn session_owner(shared: &Shared, session: &str) -> Option<String> {
    let store = &shared.backend.store;
    if let Ok(Some(owner)) = store.recorded_owner(SESSION, session) {
        return Some(owner);
    }
    let items = store.items().ok()?;
    let found = items.iter().find(|item| {
        shared.backend.orchestrator.item_sessions(&item.id).is_ok_and(|all| all.iter().any(|s| s.session == session))
    })?;
    let owner = orchestrator::owners::of(store, found);
    if let Err(error) = store.set_owner(SESSION, session, &owner) {
        tracing::warn!(%error, "the owner of a session could not be kept");
    }
    Some(owner)
}

fn hidden() -> ApiError {
    ApiError::missing(said("There is nothing here.", "No hay nada aquí.", "Não há nada aqui."))
}

pub fn admin_only() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "admin_only",
        said(
            "Only an administrator can change this.",
            "Solo un administrador puede cambiar esto.",
            "Só um administrador pode mudar isso.",
        ),
    )
}

pub fn not_allowed() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "role_denied",
        said("Your role does not allow this.", "Tu rol no permite esto.", "Seu papel não permite isso."),
    )
}

fn segments(path: &str) -> Vec<&str> {
    path.trim_start_matches('/').split('/').collect()
}

fn needed(method: &Method, parts: &[&str]) -> Option<Grant> {
    let changes = method != Method::GET && method != Method::HEAD;
    match parts {
        ["api", "permissions" | "browser" | "memories"] if changes => Some(Grant::Admin),
        ["api", "permissions", "discover" | "revoke"] | ["api", "fs", "dirs"] | ["api", "memories", "move"] => Some(Grant::Admin),
        ["api", "items" | "sessions", _, "open"] | ["api", "agents", _, "kill"] => Some(Grant::Admin),
        ["api", "admin", ..] => Some(Grant::Admin),
        ["api", "library", ..] => Some(Grant::Author),
        [
            "api",
            "items" | "conversations" | "sessions" | "terminal" | "btw" | "connections" | "applications" | "places" | "attachments" | "inbox" | "browser",
            ..,
        ] if changes => Some(Grant::Use),
        _ => None,
    }
}

fn refused(grant: Grant) -> ApiError {
    if grant == Grant::Admin { admin_only() } else { not_allowed() }
}

fn owner_of(shared: &Shared, person: &Principal, parts: &[&str]) -> ApiResult<Option<String>> {
    let store = &shared.backend.store;
    Ok(match parts {
        ["api", "items", id, ..] => item_owner(shared, id)?,
        ["api", "sessions", id, ..] => Some(session_owner(shared, id).unwrap_or_default()),
        ["api", "connections", id] | ["api", "connections", id, "call"] if !id.starts_with(crate::ai::PREFIX) => {
            Some(store.owner_of(CONNECTION, id)?)
        }
        ["api", "connections", id, ..] if id.starts_with(crate::ai::PREFIX) => {
            Some(if is_admin(shared, person) { person.owner().to_owned() } else { String::new() })
        }
        ["api", "applications", id] => Some(store.owner_of(APPLICATION, id)?),
        ["api", "attachments", id] => Some(crate::storage_access::shown_to(store, person, id)?),
        _ => None,
    })
}

pub fn check(shared: &Shared, person: &Principal, method: &Method, path: &str) -> ApiResult<()> {
    if !shared_mode() {
        return Ok(());
    }
    let parts = segments(path);
    if let Some(grant) = needed(method, &parts)
        && !crate::roles::standing(shared, person).grants.has(grant)
    {
        return Err(refused(grant));
    }
    match owner_of(shared, person, &parts)? {
        Some(owner) if !may_see(shared, person, &owner)? => Err(hidden()),
        _ => Ok(()),
    }
}

pub fn chosen_owner(shared: &Shared, person: &Principal, requested: Option<&str>) -> ApiResult<String> {
    owner_under(shared, person, requested, PersonalAccounts::configured())
}

pub fn chosen_connection_owner(shared: &Shared, person: &Principal, requested: Option<&str>) -> ApiResult<String> {
    owner_under(shared, person, requested, PersonalAccounts::configured_for(shared_mode()))
}

fn owner_under(
    shared: &Shared,
    person: &Principal,
    requested: Option<&str>,
    policy: PersonalAccounts,
) -> ApiResult<String> {
    let requested = requested.filter(|text| !text.is_empty() && *text != person.owner());
    let Some(requested) = requested else {
        return personal(person, policy);
    };
    let owner = Owner::parse(requested).ok_or_else(|| ApiError::bad(said_owner_unknown()))?;
    if access_of(shared, person)?.can_manage(&owner) {
        Ok(owner.key())
    } else {
        Err(not_allowed())
    }
}

fn personal(person: &Principal, policy: PersonalAccounts) -> ApiResult<String> {
    if may_connect(policy, Holder::Personal) {
        return Ok(person.owner().to_owned());
    }
    Err(ApiError::new(
        StatusCode::FORBIDDEN,
        "personal_accounts_denied",
        said(
            "Your administrator does not allow connecting personal accounts. Connect it for a group or the organization.",
            "Tu administrador no permite conectar cuentas personales. Conéctala para un grupo o para la organización.",
            "Seu administrador não permite conectar contas pessoais. Conecte para um grupo ou para a organização.",
        ),
    ))
}

fn said_owner_unknown() -> Spoken {
    said(
        "The owner must be the organization or a group.",
        "El dueño debe ser la organización o un grupo.",
        "O dono precisa ser a organização ou um grupo.",
    )
}

pub fn viewer_of(shared: &Shared, owner: Option<&str>) -> ApiResult<app::Viewer> {
    let reach = match owner {
        Some(owner) => shared.backend.store.reach_of(owner)?,
        None => Vec::new(),
    };
    Ok(app::Viewer { owner: owner.map(str::to_owned), reach })
}

pub fn access_of(shared: &Shared, person: &Principal) -> ApiResult<Access> {
    access_in(&shared.backend.store, person)
}

fn access_in(store: &store::Store, person: &Principal) -> ApiResult<Access> {
    let memberships = store.memberships_of(&person.user)?;
    let org_admin = !shared_mode() || crate::roles::standing_in(store, person).grants.has(Grant::Admin);
    Ok(Access { org_admin, memberships })
}

pub fn manages(shared: &Shared, viewer: &str, owner: &str) -> ApiResult<bool> {
    if viewer == owner {
        return Ok(true);
    }
    let Some(found) = Owner::parse(owner) else { return Ok(false) };
    let user = UserId(viewer.to_owned());
    let known = shared.backend.store.user(&user)?;
    let person = known.unwrap_or(Principal { user, email: String::new(), name: String::new() });
    Ok(access_of(shared, &person)?.can_manage(&found))
}

pub fn reconnected_owner(shared: &Shared, person: &Principal, provider: &str, id: &str) -> ApiResult<String> {
    let record = shared.backend.store.connection(id)?.filter(|record| record.provider == provider);
    let owner = shared.backend.store.owner_of(CONNECTION, id)?;
    if record.is_none() || (shared_mode() && !may_see(shared, person, &owner)?) {
        return Err(ApiError::missing(crate::connections::no_such_connection()));
    }
    chosen_connection_owner(shared, person, Some(&owner))
}

pub fn may_see(shared: &Shared, person: &Principal, owner: &str) -> ApiResult<bool> {
    may_see_in(&shared.backend.store, person, owner)
}

pub fn may_see_in(store: &store::Store, person: &Principal, owner: &str) -> ApiResult<bool> {
    if owner == person.owner() {
        return Ok(true);
    }
    let held = match Owner::parse(owner) {
        Some(Owner::Service(_)) => store.service_owner(owner)?,
        _ => None,
    };
    if held.as_deref() == Some(person.owner()) {
        return Ok(true);
    }
    let Some(found) = held.as_deref().or(Some(owner)).and_then(Owner::parse) else { return Ok(false) };
    Ok(access_in(store, person)?.can_use(&found))
}

pub fn live_filter(ctx: &crate::state::Ctx, person: &Principal) -> crate::live::Allowed {
    let (ctx, person) = (std::sync::Arc::clone(ctx), person.clone());
    std::sync::Arc::new(move |told: &crate::live::Told| {
        if let Some(tagged) = &told.owner {
            return may_see(&ctx, &person, tagged).unwrap_or(false);
        }
        let Ok(event) = serde_json::from_str::<serde_json::Value>(&told.data) else { return false };
        match event["session"].as_str() {
            Some(session) => session_owner(&ctx, session).is_some_and(|found| may_see(&ctx, &person, &found).unwrap_or(false)),
            None => true,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roles::{Roles, Standing, standing_from};

    fn needs_admin(method: &Method, path: &str) -> bool {
        needed(method, &segments(path)) == Some(Grant::Admin)
    }

    #[test]
    fn settings_for_everyone_need_an_administrator() {
        assert!(!needs_admin(&Method::PUT, "/api/branding"));
        assert!(needs_admin(&Method::PUT, "/api/permissions"));
        assert!(needs_admin(&Method::POST, "/api/permissions/revoke"));
        assert!(!needs_admin(&Method::GET, "/api/branding"));
        assert!(needs_admin(&Method::GET, "/api/fs/dirs"));
        assert!(needs_admin(&Method::POST, "/api/items/i-1/open"));
        assert!(!needs_admin(&Method::POST, "/api/items/i-1/rerun"));
        assert!(!needs_admin(&Method::POST, "/api/items/i-1/kill"));
        assert!(needs_admin(&Method::POST, "/api/agents/dev/kill"));
        assert!(needs_admin(&Method::GET, "/api/admin/audit"));
    }

    #[test]
    fn content_needs_an_author_and_running_needs_use() {
        assert_eq!(needed(&Method::GET, &segments("/api/library/item")), Some(Grant::Author));
        assert_eq!(needed(&Method::PUT, &segments("/api/library/item")), Some(Grant::Author));
        assert_eq!(needed(&Method::POST, &segments("/api/items")), Some(Grant::Use));
        assert_eq!(needed(&Method::POST, &segments("/api/items/i-1/rerun")), Some(Grant::Use));
        assert_eq!(needed(&Method::POST, &segments("/api/sessions/s-1/messages")), Some(Grant::Use));
        assert_eq!(needed(&Method::GET, &segments("/api/items")), None);
        assert_eq!(needed(&Method::PUT, &segments("/api/onboarding")), None);
    }

    fn configured() -> Roles {
        let access = crate::roles::Access {
            default_role: "member",
            admin_role: "admin",
            sso_claim: "groups",
            sso_groups: "uso=member, autores=author",
        };
        Roles::of(&[("admin", "use author admin"), ("author", "use author"), ("member", "use")], &access)
    }

    fn allowed(standing: &Standing, method: Method, path: &str) -> bool {
        needed(&method, &segments(path)).is_none_or(|grant| standing.grants.has(grant))
    }

    #[test]
    fn someone_in_the_use_group_runs_workflows_but_does_not_edit_content() {
        let roles = configured();
        let from_sso = roles.roles_in(&serde_json::json!({ "groups": ["uso"] }));
        let standing = standing_from(&roles, false, &from_sso);
        assert_eq!(standing.roles, ["member"]);
        assert!(allowed(&standing, Method::POST, "/api/items"));
        assert!(allowed(&standing, Method::POST, "/api/items/i-1/rerun"));
        assert!(allowed(&standing, Method::POST, "/api/items/i-1/steps/review/input"));
        assert!(!allowed(&standing, Method::PUT, "/api/library/item"));
        assert!(!allowed(&standing, Method::POST, "/api/library/item"));
        assert!(!allowed(&standing, Method::GET, "/api/admin/directory/people"));
    }

    #[test]
    fn an_author_edits_content_and_a_listed_admin_keeps_everything() {
        let roles = configured();
        let author = standing_from(&roles, false, &["author".to_owned()]);
        assert!(allowed(&author, Method::PUT, "/api/library/item"));
        assert!(!allowed(&author, Method::PUT, "/api/permissions"));
        let admin = standing_from(&roles, true, &[]);
        assert!(allowed(&admin, Method::PUT, "/api/permissions"));
        assert!(allowed(&admin, Method::PUT, "/api/library/item"));
    }

    #[test]
    fn a_new_person_has_the_access_a_non_admin_had() {
        let standing = standing_from(&configured(), false, &[]);
        for (method, path) in
            [(Method::POST, "/api/items"), (Method::PUT, "/api/branding"), (Method::GET, "/api/usage")]
        {
            assert!(allowed(&standing, method, path));
        }
        for (method, path) in
            [(Method::GET, "/api/library"), (Method::PUT, "/api/memories"), (Method::GET, "/api/fs/dirs")]
        {
            assert!(!allowed(&standing, method, path));
        }
    }

    #[test]
    fn a_role_without_use_only_reads() {
        let roles = Roles::of(
            &[("viewer", "")],
            &crate::roles::Access { default_role: "viewer", admin_role: "", sso_claim: "", sso_groups: "" },
        );
        let standing = standing_from(&roles, false, &[]);
        assert!(allowed(&standing, Method::GET, "/api/items"));
        assert!(!allowed(&standing, Method::POST, "/api/items"));
        assert!(allowed(&standing, Method::GET, "/api/inbox"));
        assert!(!allowed(&standing, Method::POST, "/api/inbox/respond"));
        assert!(!allowed(&standing, Method::POST, "/api/browser/pairing"));
        assert!(!allowed(&standing, Method::DELETE, "/api/browser/devices/d-1"));
        assert!(allowed(&standing, Method::GET, "/api/browser/devices"));
        assert!(allowed(&standing, Method::PUT, "/api/branding"));
        assert!(allowed(&standing, Method::PUT, "/api/onboarding"));
    }

    #[test]
    fn the_inbox_and_the_own_browser_need_use_and_the_shared_browser_setting_needs_an_admin() {
        assert_eq!(needed(&Method::POST, &segments("/api/inbox/respond")), Some(Grant::Use));
        assert_eq!(needed(&Method::POST, &segments("/api/browser/pairing")), Some(Grant::Use));
        assert_eq!(needed(&Method::DELETE, &segments("/api/browser/devices/d-1")), Some(Grant::Use));
        assert_eq!(needed(&Method::PUT, &segments("/api/browser")), Some(Grant::Admin));
        assert_eq!(needed(&Method::GET, &segments("/api/browser/extension.zip")), None);
    }
}
