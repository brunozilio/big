use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::response::Response;
use axum::{Extension, Json};
use domain::Language;
use domain::principal::Principal;
use domain::routing_rules::{self, Facts, RoutingBook, Run};
use orchestrator::ai_routing::Catalog;
use serde_json::{Value, json};
use store::Store;

use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::state::{Ctx, Shared};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsageTiming {
    pub check: Duration,
    pub refresh: Duration,
    pub near: f64,
}

fn seconds(text: &str, fallback: u64) -> Duration {
    Duration::from_secs(text.trim().parse().ok().filter(|value| *value > 0).unwrap_or(fallback))
}

impl UsageTiming {
    pub fn from_values(check: &str, refresh: &str, near: &str) -> Self {
        let check = seconds(check, 60);
        let near = near.trim().parse::<f64>().ok().filter(|near| near.is_finite() && *near >= 0.0).unwrap_or(10.0);
        Self { check, refresh: seconds(refresh, 300).max(check), near }
    }

    pub fn from_brand() -> Self {
        Self::from_values(
            brand::llm::ROUTING_USAGE_CHECK_SECONDS,
            brand::llm::ROUTING_USAGE_REFRESH_SECONDS,
            brand::llm::ROUTING_USAGE_NEAR_POINTS,
        )
    }
}

struct StoredRouting(Arc<Store>);

impl app::AiRouting for StoredRouting {
    fn book(&self) -> RoutingBook {
        self.0.ai_routing().unwrap_or_else(|error| {
            tracing::warn!(%error, "the AI routing rules could not be read; runs use the accounts as before");
            RoutingBook::default()
        })
    }

    fn facts(&self, run: Run<'_>) -> Facts {
        orchestrator::ai_routing::facts(&self.0, run)
    }

    fn role_fields(&self) -> Vec<String> {
        orchestrator::ai_routing::reading(&orchestrator::ai_routing::declared(), routing_rules::ROLE)
    }
}

pub fn install(shared: &Ctx) {
    app::install_ai_routing(Arc::new(StoredRouting(Arc::clone(&shared.backend.store))));
}

fn wants_usage(shared: &Shared, timing: UsageTiming, last: Option<Instant>) -> bool {
    let Ok(book) = shared.backend.store.ai_routing() else { return false };
    if book.rules.is_empty() {
        return false;
    }
    if last.is_none_or(|read| read.elapsed() >= timing.refresh) {
        return true;
    }
    let accounts = shared.backend.client.ai_accounts();
    book.wants_fresh_usage(timing.near, &|reference| {
        accounts.iter().find(|account| account.reference == reference).and_then(|account| account.used)
    })
}

pub async fn usage_loop(shared: Ctx) {
    let timing = UsageTiming::from_brand();
    let mut last: Option<Instant> = None;
    loop {
        tokio::time::sleep(timing.check).await;
        let held = Arc::clone(&shared);
        let read = tokio::task::spawn_blocking(move || {
            let wanted = wants_usage(&held, timing, last);
            if wanted {
                held.backend.client.plan_limits(held.language());
            }
            wanted
        })
        .await;
        match read {
            Ok(true) => last = Some(Instant::now()),
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "the plan usage of the AI accounts could not be read"),
        }
    }
}

fn admin(shared: &Shared, person: &Principal) -> ApiResult<()> {
    if crate::scope::is_admin(shared, person) { Ok(()) } else { Err(crate::scope::admin_only()) }
}

fn status(account: &app::RoutingAccount, language: Language) -> (&'static str, Option<String>) {
    if !account.allowed {
        ("blocked", Some(routing_rules::skip_said(routing_rules::Skip::Blocked, language)))
    } else if account.lapsed {
        ("error", Some(routing_rules::skip_said(routing_rules::Skip::Lapsed, language)))
    } else {
        ("ok", None)
    }
}

fn account_json(shared: &Shared, book: &RoutingBook, account: &app::RoutingAccount, language: Language) -> Value {
    let summaries = crate::ai::listed(shared);
    let summary = summaries.iter().find(|summary| summary.provider == account.provider);
    let name = summary.map_or_else(
        || account.provider.id().to_owned(),
        |summary| if summary.label.is_empty() { summary.name.clone() } else { summary.label.clone() },
    );
    let (status, reason) = status(account, language);
    let mut shown = json!({
        "ref": account.reference, "provider": account.provider.id(), "providerName": name,
        "label": account.label, "way": if account.service { "api" } else { "subscription" }, "status": status,
        "usageCap": book.cap(&account.reference), "usage": account.used,
    });
    if let Some(reason) = reason {
        shown["reason"] = json!(reason);
    }
    shown
}

fn catalog(shared: &Shared) -> Catalog<'_> {
    Catalog {
        store: &shared.backend.store,
        workflows: shared.backend.orchestrator.workflows(),
        language: shared.language(),
        now: crate::auth::settings::now(),
    }
}

fn fields_json(catalog: &Catalog<'_>) -> ApiResult<Vec<Value>> {
    let listed = orchestrator::ai_routing::listed(catalog, &orchestrator::ai_routing::declared())?;
    Ok(listed
        .into_iter()
        .map(|field| {
            let values: Vec<Value> =
                field.values.into_iter().map(|choice| json!({ "id": choice.id, "label": choice.label })).collect();
            json!({ "key": field.key, "label": field.label, "values": values })
        })
        .collect())
}

fn listing(shared: &Shared, book: &RoutingBook) -> ApiResult<Value> {
    let language = shared.language();
    let accounts: Vec<Value> = shared
        .backend
        .client
        .ai_accounts()
        .iter()
        .map(|account| account_json(shared, book, account, language))
        .collect();
    Ok(json!({
        "rules": book.rules, "pools": book.pools, "accounts": accounts, "fields": fields_json(&catalog(shared))?,
    }))
}

pub async fn get(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    let listed = tokio::task::spawn_blocking(move || listing(&shared, &shared.backend.store.ai_routing()?))
        .await
        .map_err(ApiError::failed)??;
    Ok(reply(listed))
}

fn invalid(error: &routing_rules::Invalid) -> ApiError {
    let [english, spanish, portuguese] = error.said();
    ApiError::bad(said(english, spanish, portuguese))
}

fn trimmed(text: &str) -> String {
    text.trim().to_owned()
}

fn tidy(book: &mut RoutingBook) {
    for rule in &mut book.rules {
        rule.id = trimmed(&rule.id);
        rule.model = rule.model.take().map(|model| trimmed(&model)).filter(|model| !model.is_empty());
        for condition in &mut rule.when {
            condition.field = trimmed(&condition.field);
            condition.values = condition.values.iter().map(|value| trimmed(value)).filter(|v| !v.is_empty()).collect();
        }
        rule.uses = rule.uses.iter().map(|entry| trimmed(entry)).filter(|entry| !entry.is_empty()).collect();
    }
    for pool in &mut book.pools {
        pool.id = trimmed(&pool.id);
        pool.accounts = pool.accounts.iter().map(|account| trimmed(account)).filter(|a| !a.is_empty()).collect();
    }
    for setting in &mut book.accounts {
        setting.reference = trimmed(&setting.reference);
    }
}

fn saved(shared: &Shared, person: &Principal, mut book: RoutingBook) -> ApiResult<Value> {
    tidy(&mut book);
    let accounts = shared.backend.client.ai_accounts().into_iter().map(|account| account.reference).collect();
    let known = orchestrator::ai_routing::known(&catalog(shared), accounts)?;
    routing_rules::validate(&book, &known).map_err(|error| invalid(&error))?;
    shared.backend.store.set_ai_routing(&book)?;
    tracing::info!(
        target: "audit", by = %person.user.as_str(), rules = book.rules.len(), pools = book.pools.len(),
        "ai_routing.saved"
    );
    listing(shared, &book)
}

pub async fn put(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(body): Json<RoutingBook>,
) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    let listed =
        tokio::task::spawn_blocking(move || saved(&shared, &person, body)).await.map_err(ApiError::failed)??;
    Ok(reply(listed))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::UsageTiming;

    #[test]
    fn the_usage_timing_follows_the_config_and_falls_back_on_broken_values() {
        let shipped = UsageTiming::from_brand();
        let wanted = UsageTiming::from_values(
            brand::llm::ROUTING_USAGE_CHECK_SECONDS,
            brand::llm::ROUTING_USAGE_REFRESH_SECONDS,
            brand::llm::ROUTING_USAGE_NEAR_POINTS,
        );
        assert_eq!(shipped, wanted);
        let set = UsageTiming::from_values("30", "120", "5");
        assert_eq!((set.check, set.refresh, set.near), (Duration::from_secs(30), Duration::from_secs(120), 5.0));
        let broken = UsageTiming::from_values("x", "0", "-1");
        assert_eq!((broken.check, broken.refresh, broken.near), (Duration::from_secs(60), Duration::from_secs(300), 10.0));
        assert_eq!(UsageTiming::from_values("90", "30", "10").refresh, Duration::from_secs(90));
    }
}
