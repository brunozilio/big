use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::Response;
use axum::{Extension, Json};
use domain::Language;
use domain::principal::Principal;
use domain::routing_rules::{self, AiRule, Known, Routing, Who};
use serde::Deserialize;
use serde_json::{Value, json};
use store::Store;

use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::{Ctx, Shared};

const REFRESH_EVERY: Duration = Duration::from_secs(300);

struct StoredRouting(Arc<Store>);

impl app::AiRouting for StoredRouting {
    fn rules(&self) -> Vec<AiRule> {
        self.0.ai_rules().unwrap_or_else(|error| {
            tracing::warn!(%error, "the AI routing rules could not be read; runs use the accounts as before");
            Vec::new()
        })
    }

    fn who(&self, owner: Option<&str>, item: Option<&str>) -> Who {
        orchestrator::ai_routing::of_run(&self.0, owner, item)
    }
}

pub fn install(shared: &Ctx) {
    app::install_ai_routing(Arc::new(StoredRouting(Arc::clone(&shared.backend.store))));
}

pub async fn usage_loop(shared: Ctx) {
    loop {
        tokio::time::sleep(REFRESH_EVERY).await;
        if shared.backend.store.ai_rules().is_ok_and(|rules| !rules.is_empty()) {
            let held = Arc::clone(&shared);
            let read = tokio::task::spawn_blocking(move || held.backend.client.plan_limits(held.language())).await;
            if let Err(error) = read {
                tracing::warn!(%error, "the plan usage of the AI accounts could not be read");
            }
        }
    }
}

fn admin(shared: &Shared, person: &Principal) -> ApiResult<()> {
    if crate::scope::is_admin(shared, person) { Ok(()) } else { Err(crate::scope::admin_only()) }
}

fn every_role(language: Language) -> &'static str {
    language.pick("every role", "todos los roles", "todos os papéis")
}

fn account_json(shared: &Shared, account: &app::RoutingAccount, language: Language) -> Value {
    let summaries = crate::ai::listed(shared);
    let summary = summaries.iter().find(|summary| summary.provider == account.provider);
    let name = summary.map_or_else(
        || account.provider.id().to_owned(),
        |summary| if summary.label.is_empty() { summary.name.clone() } else { summary.label.clone() },
    );
    let (status, reason) = if !account.allowed {
        ("blocked", Some(routing_rules::skip_said(routing_rules::Skip::Blocked, language)))
    } else if account.lapsed {
        ("error", Some(routing_rules::skip_said(routing_rules::Skip::Lapsed, language)))
    } else {
        ("ok", None)
    };
    let mut shown = json!({
        "ref": account.reference, "provider": account.provider.id(), "providerName": name,
        "label": account.label, "way": if account.service { "api" } else { "subscription" }, "status": status,
    });
    if let Some(reason) = reason {
        shown["reason"] = json!(reason);
    }
    shown
}

fn listing(shared: &Shared, rules: &[AiRule]) -> ApiResult<Value> {
    let language = shared.language();
    let roles: Vec<Value> = shared
        .backend
        .client
        .model_tiers()
        .all()
        .iter()
        .map(|tier| json!({ "key": tier.name, "label": tier.label_in(language) }))
        .collect();
    let accounts: Vec<Value> =
        shared.backend.client.ai_accounts().iter().map(|account| account_json(shared, account, language)).collect();
    let store = &shared.backend.store;
    let people: Vec<Value> = store
        .people(crate::auth::settings::now())?
        .into_iter()
        .map(|person| {
            let principal = person.principal;
            let name = if principal.name.trim().is_empty() { principal.email.clone() } else { principal.name };
            json!({ "id": principal.user, "name": name })
        })
        .collect();
    let teams: Vec<Value> =
        store.team_names()?.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
    Ok(json!({
        "rules": rules, "roles": roles, "accounts": accounts,
        "subjects": { "people": people, "teams": teams },
    }))
}

fn known(shared: &Shared) -> ApiResult<Known> {
    let store = &shared.backend.store;
    Ok(Known {
        accounts: shared.backend.client.ai_accounts().into_iter().map(|account| account.reference).collect(),
        roles: shared.backend.client.model_tiers().all().iter().map(|tier| tier.name.clone()).collect(),
        people: store
            .people(crate::auth::settings::now())?
            .into_iter()
            .map(|person| person.principal.user.as_str().to_owned())
            .collect(),
        teams: store.team_names()?.into_iter().map(|(id, _)| id).collect(),
    })
}

pub async fn get(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    let listed = tokio::task::spawn_blocking(move || listing(&shared, &shared.backend.store.ai_rules()?))
        .await
        .map_err(ApiError::failed)??;
    Ok(reply(listed))
}

#[derive(Deserialize)]
pub struct Saved {
    rules: Vec<AiRule>,
}

fn invalid(error: &routing_rules::Invalid) -> ApiError {
    let [english, spanish, portuguese] = error.said();
    ApiError::bad(said(english, spanish, portuguese))
}

fn saved(shared: &Shared, person: &Principal, mut rules: Vec<AiRule>) -> ApiResult<Value> {
    for rule in &mut rules {
        rule.id = rule.id.trim().to_owned();
        rule.role = rule.role.take().map(|role| role.trim().to_ascii_lowercase()).filter(|role| !role.is_empty());
        rule.model = rule.model.take().map(|model| model.trim().to_owned()).filter(|model| !model.is_empty());
    }
    routing_rules::validate(&rules, &known(shared)?, every_role(shared.language())).map_err(|error| invalid(&error))?;
    shared.backend.store.set_ai_rules(&rules)?;
    tracing::info!(target: "audit", by = %person.user.as_str(), rules = rules.len(), "ai_routing.saved");
    listing(shared, &rules)
}

pub async fn put(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(body): Json<Saved>,
) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    let listed =
        tokio::task::spawn_blocking(move || saved(&shared, &person, body.rules)).await.map_err(ApiError::failed)??;
    Ok(reply(listed))
}

#[derive(Deserialize)]
pub struct Asked {
    person: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    application: Option<String>,
}

fn previewed(shared: &Shared, asked: &Asked) -> ApiResult<Value> {
    let store = &shared.backend.store;
    let rules = store.ai_rules()?;
    let application = asked.application.as_deref().filter(|application| !application.is_empty());
    let who = orchestrator::ai_routing::for_work(store, asked.person.trim(), application);
    let role = asked.role.as_deref().map(str::trim).filter(|role| !role.is_empty());
    let client = &shared.backend.client;
    let Some(routing) = client.ai_route(&rules, &who, role) else {
        return Ok(json!({ "rule": null, "accounts": [], "skipped": [] }));
    };
    Ok(preview_json(shared, &routing))
}

fn preview_json(shared: &Shared, routing: &Routing) -> Value {
    let language = shared.language();
    let skipped: Vec<Value> = routing
        .skipped
        .iter()
        .map(|skipped| json!({ "ref": skipped.account, "reason": routing_rules::skip_said(skipped.skip, language) }))
        .collect();
    let mut shown = json!({ "rule": routing.winner, "accounts": routing.accounts, "skipped": skipped });
    if routing.refused() {
        let label = |reference: &str| shared.backend.client.ai_account_label(reference);
        shown["refusal"] = json!(routing_rules::refusal(routing, language, &label));
    }
    shown
}

pub async fn preview(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(asked): Json<Asked>,
) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    let shown = tokio::task::spawn_blocking(move || previewed(&shared, &asked)).await.map_err(ApiError::failed)??;
    Ok(reply(shown))
}
