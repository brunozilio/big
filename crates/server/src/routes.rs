use std::collections::HashMap;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, delete, get, patch, post, put};
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};

use crate::error::{ApiError, most_body, said};
use crate::state::Ctx;
use crate::{applications, attachments, branding, connections, folders, items, lease, models, sessions, usage};

fn groups() -> Router<Ctx> {
    Router::new()
        .route("/api/admin/service-accounts", get(crate::groups::services).put(crate::groups::assign_service))
        .route("/api/me/groups", get(crate::own_groups::list))
        .route("/api/groups", post(crate::groups::create))
        .route("/api/ai/routing", get(crate::ai_routing::get).put(crate::ai_routing::put))
        .route("/api/ai/routing/values", get(crate::ai_routing::values))
        .route("/api/ai/locals", get(crate::ai_locals::list))
        .route("/api/ai/locals/{provider}/{key}", delete(crate::ai_locals::remove))
        .route("/api/ai/locals/{provider}/{key}/resume", post(crate::ai_locals::resume))
        .route("/api/groups/{group}/logo", get(crate::group_logo::get))
        .route("/api/admin/directory/groups/{group}/logo", put(crate::group_logo::put))
        .route("/api/groups/{group}", patch(crate::groups::rename).delete(crate::groups::remove))
        .route("/api/groups/{group}/members/{user}", put(crate::groups::set_member).delete(crate::groups::remove_member))
        .route("/api/groups/{group}/grants/{to}", put(crate::groups::grant).delete(crate::groups::revoke))
        .merge(directory())
}

fn directory() -> Router<Ctx> {
    use crate::directory as d;
    Router::new()
        .route("/api/admin/directory/people", get(d::people).post(d::add_person))
        .route("/api/admin/directory/people/{id}", get(d::person).patch(d::edit_person).delete(d::remove_person))
        .route("/api/admin/directory/groups", get(d::groups).post(d::create_group))
        .route("/api/admin/directory/groups/{group}", get(d::group).patch(d::rename_group).delete(d::remove_group))
        .route("/api/admin/directory/groups/{group}/people/{person}", put(d::set_member).delete(d::remove_member))
}

fn work() -> Router<Ctx> {
    Router::new()
        .route("/api/items", get(items::list).post(items::create))
        .route("/api/conversations", get(crate::conversations::inbox).post(crate::conversations::start))
        .route("/api/contacts", get(crate::conversations::contacts))
        .route("/api/conversations/{id}", get(crate::conversations::thread).patch(crate::conversations::change))
        .route("/api/conversations/{id}/read", post(crate::conversations::read))
        .route("/api/workflows/grouping", get(items::grouping))
        .route("/api/ui/modules", get(crate::ui_modules::list))
        .route("/api/ui/modules/{layer}/{*path}", get(crate::ui_modules::module))
        .route("/api/items/{id}/rerun", post(items::rerun))
        .route("/api/items/{id}/cancel", post(items::cancel))
        .route("/api/items/{id}/kill", post(crate::kill::item))
        .route("/api/agents/{name}/kill", post(crate::kill::agent))
        .route("/api/items/{id}/branches", get(items::branches))
        .route("/api/items/{id}/base", post(items::base))
        .route("/api/items/{id}/open", post(crate::editor::open_folders))
        .route("/api/items/{id}/usage", get(crate::item_usage::usage))
        .route("/api/items/{id}/archive", post(crate::archive::archive).delete(crate::archive::unarchive))
        .route("/api/items/{id}/steps/{step}", get(items::step))
        .route("/api/items/{id}/steps/{step}/input", post(crate::inbox::human))
}

fn api() -> Router<Ctx> {
    crate::catalog::routes(crate::auth::routes()).merge(groups()).merge(work()).merge(crate::cli::routes()).merge(crate::terminal::routes()).merge(crate::peers::routes())
        .route("/api/sessions/{id}", get(sessions::open))
        .route("/api/sessions/{id}/messages", post(sessions::send))
        .route("/api/sessions/{id}/respond", post(sessions::respond))
        .route("/api/sessions/{id}/stop", post(sessions::stop))
        .route("/api/sessions/{id}/jobs/{job}/stop", post(sessions::stop_job))
        .route("/api/sessions/{id}/side", post(sessions::side))
        .route("/api/sessions/{id}/open", post(crate::editor::open))
        .route("/api/sessions/{id}/screens/{screen}", get(crate::screens_view::watch))
        .route("/api/sessions/{id}/screens/{screen}/focus", post(crate::screens_view::focus))
        .route("/api/btw", post(crate::btw::ask))
        .route("/api/inbox", get(crate::inbox::list))
        .route("/api/inbox/respond", post(crate::inbox::respond))
        .route("/api/inbox/batch", post(crate::inbox::batch))
        .route("/api/inbox/claim", post(crate::inbox::claim))
        .route("/api/inbox/release", post(crate::inbox::release))
        .route("/api/connections", get(connections::list))
        .route("/api/connections/oauth/callback", get(connections::callback))
        .route("/oauth/callback", get(connections::callback))
        .route(crate::relay::LOOPBACK_ROUTE, get(crate::relay::returned))
        .route("/api/connections/device/poll", post(connections::poll))
        .route("/api/connections/{id}", delete(connections::remove))
        .route("/api/connections/{id}/start", post(connections::start))
        .route("/api/connections/{id}/call", post(connections::call))
        .route("/api/models", get(models::list))
        .route("/api/usage/limits", get(crate::limits::list))
        .route("/api/usage", get(usage::report))
        .route("/api/branding", get(branding::get).put(branding::put))
        .route(branding::LOGO_ROUTE, get(branding::logo))
        .route(branding::FAVICON_ROUTE, get(branding::favicon))
        .route("/api/onboarding", get(crate::onboarding::get).put(crate::onboarding::put))
        .route("/api/repositories/discover", post(crate::repository_discovery::discover))
        .route("/api/applications", get(applications::list).post(applications::create))
        .route("/api/applications/{id}", put(applications::update).delete(applications::remove))
        .route(&lease::route(), get(lease::callback))
        .route(crate::workspaces::CREDENTIALS_PATH, get(crate::workspaces::credentials))
        .route("/api/fs/dirs", get(folders::dirs))
        .route("/api/attachments", post(attachments::upload))
        .route("/api/attachments/{id}", get(attachments::download))
        .route("/api/artifacts/{id}", get(crate::artifacts::meta))
        .route("/api/artifacts/{id}/content", get(crate::artifacts::content))
        .route("/api/permissions", get(crate::permissions::get).put(crate::permissions::put))
        .route("/api/permissions/revoke", post(crate::permissions::revoke))
        .route(
            "/api/permissions/discover",
            get(crate::discover::status).post(crate::discover::discover).delete(crate::discover::dismiss),
        )
        .route("/api/memories", get(crate::memories::list).post(crate::memories::edit))
        .route("/api/memories/move", post(crate::memories::moved))
        .route("/api/library", get(crate::library::list))
        .route("/api/library/assist", post(crate::library::assist))
        .route("/api/library/tools", get(crate::library::tools))
        .route("/api/library/hints", post(crate::library::hints))
        .route("/api/library/outline", post(crate::library::outline))
        .route("/api/library/act", post(crate::library::act))
        .route(
            "/api/library/item",
            get(crate::library::open)
                .put(crate::library::save)
                .post(crate::library::create)
                .delete(crate::library::restore),
        )
        .route("/api/browser", get(crate::browsers::status).put(crate::browsers::set))
        .route(browser::ROUTE, get(crate::browsers::connect))
        .route(crate::browser_devices::PAIRING, post(crate::browser_devices::pairing))
        .route(browser::LOGIC_ROUTE, get(crate::browser_devices::logic))
        .route(crate::browser_devices::CLAIM, post(crate::browser_devices::claim))
        .route(crate::browser_devices::STREAM, get(crate::browser_devices::stream))
        .route(crate::browser_devices::REPLY, post(crate::browser_devices::answer))
        .route(crate::browser_devices::LOOPBACK, post(crate::browser_devices::loopback))
        .route(crate::browser_devices::PACKAGE, get(crate::browser_devices::package))
        .route(crate::browser_devices::DEVICES, get(crate::browser_devices::devices))
        .route(crate::browser_devices::DEVICE, delete(crate::browser_devices::forget))
        .route(crate::mcp::route(), post(crate::mcp::post).get(crate::mcp::other).delete(crate::mcp::ended))
        .route("/api/admin/audit", get(crate::audit::list))
        .route("/api/admin/audit/export", get(crate::audit::export))
        .route("/api/admin/audit/facets", get(crate::audit::facets))
        .route("/api/admin/audit/verify", get(crate::audit::verify))
        .route("/api/admin/people/{id}/password", put(crate::auth::reset_password))
        .route("/api/admin/people/{id}/roles", put(crate::people::assign))
        .route("/api/admin/roles", get(crate::people::roles))
        .route("/api/admin/people/{id}/sessions", delete(crate::people::sign_out))
        .route("/api/live", get(live))
        .route(
            "/api/{*rest}",
            any(|| async {
                ApiError::missing(said(
                    "There is no such address.",
                    "No existe esa dirección.",
                    "Não há esse endereço.",
                ))
            }),
        )
}

async fn live(
    State(ctx): State<Ctx>,
    axum::Extension(person): axum::Extension<domain::principal::Principal>,
    headers: axum::http::HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let after = query.get("after").map(String::as_str);
    let opened = std::sync::Arc::clone(&ctx);
    if !crate::scope::shared_mode() {
        let told = ctx.live.response(after);
        tokio::task::spawn_blocking(move || crate::news::catch_up(&opened, domain::principal::LOCAL_USER));
        return ctx.drain.ending(told);
    }
    let told = ctx.live.response_for(person.owner(), crate::scope::live_filter(&ctx, &person), after);
    let viewer = person.owner().to_owned();
    tokio::task::spawn_blocking(move || crate::news::catch_up(&opened, &viewer));
    ctx.drain.ending(crate::auth::session::lasting(&ctx, &headers, told))
}

fn chosen_folder() -> Option<PathBuf> {
    Some(PathBuf::from(brand::server::ASSETS_DIR.get())).filter(|folder| folder.join("index.html").is_file())
}

fn from_folder(api: Router<Ctx>, dist: &Path) -> Router<Ctx> {
    let base = crate::auth::settings::base_path();
    if base.is_empty() {
        return api.fallback_service(ServeDir::new(dist).fallback(ServeFile::new(dist.join("index.html"))));
    }
    let index = dist.join("index.html");
    let page = get(move || {
        let (index, base) = (index.clone(), base.clone());
        async move {
            match std::fs::read(&index) {
                Ok(bytes) => {
                    ([(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")], page::based(&bytes, &base))
                        .into_response()
                }
                Err(_) => (StatusCode::SERVICE_UNAVAILABLE, Html(page::MISSING)).into_response(),
            }
        }
    });
    api.fallback_service(ServeDir::new(dist).append_index_html_on_directories(false).fallback(page))
}

pub fn router(ctx: Ctx) -> Router {
    let bundle = ctx.bundle;
    let api = api();
    let app = match chosen_folder() {
        Some(dist) => from_folder(api, &dist),
        None if page::has_index(bundle) => {
            let base = crate::auth::settings::base_path();
            api.fallback(move |uri: Uri| async move { page::serve_at(bundle, &uri, &base) })
        }
        None => api.fallback(|| async { (StatusCode::SERVICE_UNAVAILABLE, Html(page::MISSING)).into_response() }),
    };
    app.merge(crate::ready::routes())
        .layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::drain::refused))
        .layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::peers::routed))
        .layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::auth::gate))
        .layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::peers::received))
        .layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::error::localized))
        .layer(DefaultBodyLimit::max(most_body()))
        .layer(CompressionLayer::new())
        .layer(axum::middleware::from_fn(crate::access::logged))
        .with_state(ctx)
}
