use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::response::Response;
use axum::{Extension, Json};
use domain::Language;
use domain::principal::Principal;
use domain::routing_rules::{self, AiRule, Choice, Facts, Pool, RoutingBook, Run, Spread, Target, Upgrade, Use};
use orchestrator::ai_routing::Catalog;
use serde::Deserialize;
use serde_json::{Value, json};
use store::Store;
use store::directory_pages::{Search, limit_of};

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
            brand::llm::ROUTING_USAGE_CHECK_SECONDS.get(),
            brand::llm::ROUTING_USAGE_REFRESH_SECONDS.get(),
            brand::llm::ROUTING_USAGE_NEAR_POINTS.get(),
        )
    }
}

struct StoredRouting {
    store: Arc<Store>,
    client: app::Client,
}

fn former(accounts: &[app::RoutingAccount]) -> Vec<(String, String)> {
    accounts.iter().map(|account| (account.former.clone(), account.id.clone())).collect()
}

fn stored(store: &Store, accounts: &[app::RoutingAccount]) -> store::Result<RoutingBook> {
    orchestrator::ai_routing::book(store, former(accounts))
}

impl app::AiRouting for StoredRouting {
    fn book(&self) -> RoutingBook {
        stored(&self.store, &self.client.ai_accounts()).unwrap_or_else(|error| {
            tracing::warn!(%error, "the AI routing rules could not be read; runs use the accounts as before");
            RoutingBook::default()
        })
    }

    fn facts(&self, run: Run<'_>) -> Facts {
        orchestrator::ai_routing::facts(&self.store, run)
    }

    fn role_fields(&self) -> Vec<String> {
        orchestrator::ai_routing::role_fields(&orchestrator::ai_routing::declared())
    }

    fn purpose_fields(&self) -> Vec<String> {
        orchestrator::ai_routing::purpose_fields(&orchestrator::ai_routing::declared())
    }
}

pub fn install(shared: &Ctx) {
    let store = Arc::clone(&shared.backend.store);
    app::install_ai_routing(Arc::new(StoredRouting { store, client: shared.backend.client.clone() }));
}

fn wants_usage(shared: &Shared, timing: UsageTiming, last: Option<Instant>) -> bool {
    let accounts = shared.backend.client.ai_accounts();
    let Ok(book) = stored(&shared.backend.store, &accounts) else { return false };
    if book.rules.is_empty() {
        return false;
    }
    if last.is_none_or(|read| read.elapsed() >= timing.refresh) {
        return true;
    }
    book.wants_fresh_usage(timing.near, &|id, window| {
        accounts.iter().find(|account| account.id == id).and_then(|account| routing_rules::used_in(&account.windows, window))
    })
}

const USAGE: &str = "usage";

fn polls_usage(shared: &Shared, timing: UsageTiming) -> bool {
    let Some(together) = shared.backend.peers.together() else { return true };
    let lasts = i64::try_from((timing.check * 3).as_millis()).unwrap_or(i64::MAX);
    match database::Claim::take(together.store.database(), USAGE, &together.id, lasts) {
        Ok(taken) => taken.is_some(),
        Err(error) => {
            tracing::warn!(%error, "whose turn it is to read the plan usage is unknown");
            false
        }
    }
}

pub async fn usage_loop(shared: Ctx) {
    let timing = UsageTiming::from_brand();
    let mut last: Option<Instant> = None;
    loop {
        tokio::time::sleep(timing.check).await;
        let held = Arc::clone(&shared);
        let read = tokio::task::spawn_blocking(move || {
            let wanted = polls_usage(&held, timing) && wants_usage(&held, timing, last);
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

struct Seen {
    language: Language,
    summaries: Vec<domain::provider::ProviderSummary>,
    models: Vec<app::Model>,
}

fn seen(shared: &Shared) -> Seen {
    let models = crate::models::known(shared).unwrap_or_else(|error| {
        tracing::warn!(?error, "the models of the AI accounts could not be listed");
        Vec::new()
    });
    Seen { language: shared.language(), summaries: crate::ai::listed(shared), models }
}

fn account_json(seen: &Seen, account: &app::RoutingAccount) -> Value {
    let summary = seen.summaries.iter().find(|summary| summary.provider == account.provider);
    let name = summary.map_or_else(
        || account.provider.id().to_owned(),
        |summary| if summary.label.is_empty() { summary.name.clone() } else { summary.label.clone() },
    );
    let (status, reason) = status(account, seen.language);
    let (way, way_label) = app::way_shown(account.provider, &account.way, seen.language);
    let windows: Vec<Value> = account
        .windows
        .iter()
        .map(|found| json!({ "id": found.id, "label": found.label, "usage": found.used }))
        .collect();
    let models: Vec<Value> = seen
        .models
        .iter()
        .filter(|model| model.provider == account.provider && app::within_policy(model.provider, &model.id))
        .map(|model| json!({ "id": model.id, "label": model.label }))
        .collect();
    let mut shown = json!({
        "id": account.id, "connection": format!("{}{}", crate::ai::PREFIX, account.former), "provider": account.provider.id(), "providerName": name,
        "label": app::account_shown(account.provider, &account.label),
        "way": way, "wayLabel": way_label, "status": status,
        "usage": routing_rules::used_in(&account.windows, None), "windows": windows, "models": models,
    });
    if let Some(reason) = reason {
        shown["reason"] = json!(reason);
    }
    shown
}

fn catalog(shared: &Shared) -> Catalog<'_> {
    Catalog {
        store: &shared.backend.store,
        data: &shared.backend.data,
        workflows: shared.backend.orchestrator.workflows(),
        language: shared.language(),
    }
}

fn choice_json(choice: &Choice) -> Value {
    json!({ "id": choice.id, "label": choice.label })
}

fn fields_json(catalog: &Catalog<'_>, book: &RoutingBook) -> ApiResult<Vec<Value>> {
    let declared = orchestrator::ai_routing::declared();
    let listed = orchestrator::ai_routing::listed(catalog, &declared)?;
    let mut shown = Vec::new();
    for (spec, field) in declared.iter().zip(listed) {
        let mut values = field.values;
        for choice in orchestrator::ai_routing::chosen(catalog, spec, book)? {
            if !values.iter().any(|known| known.id == choice.id) {
                values.push(choice);
            }
        }
        let values: Vec<Value> = values.iter().map(choice_json).collect();
        let search = orchestrator::ai_routing::searchable(spec);
        shown.push(json!({ "key": field.key, "label": field.label, "values": values, "search": search }));
    }
    Ok(shown)
}

fn spreads_json(language: Language) -> Vec<Value> {
    Spread::ALL
        .iter()
        .map(|spread| json!({ "key": spread.key(), "label": routing_rules::spread_said(*spread, language) }))
        .collect()
}

fn listing(shared: &Shared, book: &RoutingBook, accounts: &[app::RoutingAccount]) -> ApiResult<Value> {
    let seen = seen(shared);
    let shown: Vec<Value> = accounts.iter().map(|account| account_json(&seen, account)).collect();
    Ok(json!({
        "version": version(book), "rules": book.rules, "pools": book.pools, "accounts": shown, "fields": fields_json(&catalog(shared), book)?,
        "spreads": spreads_json(seen.language),
    }))
}

fn version(book: &RoutingBook) -> String {
    let text = serde_json::to_string(&(&book.rules, &book.pools)).unwrap_or_default();
    platform::crypto::hex(&platform::crypto::sha256(text.as_bytes()))
}

fn overtaken() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "overtaken",
        said(
            "Someone else changed these rules. Discard to see them, or save again to replace them.",
            "Otra persona cambió estas reglas. Descarta para verlas o guarda de nuevo para reemplazarlas.",
            "Outra pessoa mudou estas regras. Descarte para ver como estão ou salve de novo para substituir.",
        ),
    )
}

fn kept(store: &Store, book: &RoutingBook, seen: Option<&str>, accounts: &[app::RoutingAccount]) -> ApiResult<()> {
    let Some(seen) = seen else { return Ok(store.set_ai_routing(book)?) };
    let plain = Upgrade::default();
    let before = store.ai_routing(&plain)?;
    let same = version(&stored(store, accounts)?) == seen;
    if same && store.swap_ai_routing(&plain, book, |now| *now == before)? { Ok(()) } else { Err(overtaken()) }
}

fn current(shared: &Shared) -> ApiResult<Value> {
    let accounts = shared.backend.client.ai_accounts();
    listing(shared, &stored(&shared.backend.store, &accounts)?, &accounts)
}

pub async fn get(State(ctx): State<Ctx>, Extension(person): Extension<Principal>) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let shared = Arc::clone(&ctx);
    let listed = tokio::task::spawn_blocking(move || current(&shared)).await.map_err(ApiError::failed)??;
    Ok(reply(listed))
}

#[derive(Debug, Deserialize)]
pub struct Asked {
    field: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    cursor: String,
    #[serde(default)]
    limit: Option<usize>,
}

pub async fn values(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Query(asked): Query<Asked>,
) -> ApiResult<Response> {
    admin(&ctx, &person)?;
    let limit = limit_of(asked.limit, brand::directory::PAGE.get(), brand::directory::MOST_PAGE.get());
    let search = Search { text: asked.q, after: crate::directory::cursor_of(&asked.cursor)?, limit };
    let declared = orchestrator::ai_routing::declared();
    let page = match declared.iter().find(|field| field.key == asked.field) {
        Some(field) => orchestrator::ai_routing::values_page(&catalog(&ctx), field, &search)?,
        None => None,
    };
    let page = page.ok_or_else(|| {
        ApiError::missing(said(
            "This condition has no values to search.",
            "Esta condición no tiene valores para buscar.",
            "Essa condição não tem valores para buscar.",
        ))
    })?;
    Ok(crate::directory::page_json(page, choice_json))
}

fn invalid(error: &routing_rules::Invalid) -> ApiError {
    let [english, spanish, portuguese] = error.said();
    ApiError::bad(said(english, spanish, portuguese))
}

fn trimmed(text: &str) -> String {
    text.trim().to_owned()
}

#[derive(Debug, Deserialize)]
pub struct Body {
    #[serde(default)]
    rules: Vec<AiRule>,
    #[serde(default)]
    pools: Vec<Pool>,
    #[serde(default)]
    version: Option<String>,
}

fn tidy_use(entry: Use) -> Option<Use> {
    let target = match &entry.target {
        Target::Account(id) => Target::Account(trimmed(id)),
        Target::Pool(id) => Target::Pool(trimmed(id)),
    };
    let (Target::Account(id) | Target::Pool(id)) = &target;
    let window = entry.window.as_deref().map(str::trim).filter(|window| !window.is_empty());
    (!id.is_empty()).then(|| Use::of(target.clone()).limited(entry.cap, window))
}

fn tidy(body: Body) -> RoutingBook {
    let mut book = RoutingBook { rules: body.rules, pools: body.pools };
    for rule in &mut book.rules {
        rule.id = trimmed(&rule.id);
        rule.model = rule.model.take().map(|model| trimmed(&model)).filter(|model| !model.is_empty());
        for condition in &mut rule.when {
            condition.field = trimmed(&condition.field);
            condition.values = condition.values.iter().map(|value| trimmed(value)).filter(|v| !v.is_empty()).collect();
        }
        rule.uses = std::mem::take(&mut rule.uses).into_iter().filter_map(tidy_use).collect();
    }
    for pool in &mut book.pools {
        pool.id = trimmed(&pool.id);
        pool.accounts = pool.accounts.iter().map(|account| trimmed(account)).filter(|a| !a.is_empty()).collect();
    }
    book
}

fn saved(shared: &Shared, person: &Principal, body: Body) -> ApiResult<Value> {
    let seen = body.version.clone();
    let book = orchestrator::ai_routing::tiers_settled(tidy(body));
    let accounts = shared.backend.client.ai_accounts();
    let ids = accounts.iter().map(|account| account.id.clone()).collect();
    let known = orchestrator::ai_routing::known(&catalog(shared), ids, &book)?;
    routing_rules::validate(&book, &known).map_err(|error| invalid(&error))?;
    kept(&shared.backend.store, &book, seen.as_deref(), &accounts)?;
    tracing::info!(
        target: "audit", by = %person.user.as_str(), rules = book.rules.len(), pools = book.pools.len(),
        "ai_routing.saved"
    );
    listing(shared, &book, &accounts)
}

pub async fn put(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Json(body): Json<Body>,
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
            brand::llm::ROUTING_USAGE_CHECK_SECONDS.get(),
            brand::llm::ROUTING_USAGE_REFRESH_SECONDS.get(),
            brand::llm::ROUTING_USAGE_NEAR_POINTS.get(),
        );
        assert_eq!(shipped, wanted);
        let set = UsageTiming::from_values("30", "120", "5");
        assert_eq!((set.check, set.refresh, set.near), (Duration::from_secs(30), Duration::from_secs(120), 5.0));
        let broken = UsageTiming::from_values("x", "0", "-1");
        assert_eq!((broken.check, broken.refresh, broken.near), (Duration::from_secs(60), Duration::from_secs(300), 10.0));
        assert_eq!(UsageTiming::from_values("90", "30", "10").refresh, Duration::from_secs(90));
    }
}
