use std::collections::HashMap;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, delete, get, patch, post, put};
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};

use crate::error::{ApiError, said};
use crate::state::Ctx;
use crate::{applications, attachments, branding, connections, folders, items, lease, models, sessions, usage};

const MOST_BODY_BYTES: usize = 32 * 1024 * 1024;

fn teams() -> Router<Ctx> {
    Router::new()
        .route("/api/admin/service-accounts", put(crate::teams::assign_service))
        .route("/api/teams", get(crate::teams::list).post(crate::teams::create))
        .route("/api/ai/routing", get(crate::ai_routing::get).put(crate::ai_routing::put))
        .route("/api/teams/{team}", patch(crate::teams::rename).delete(crate::teams::remove))
        .route("/api/teams/{team}/members/{user}", put(crate::teams::set_member).delete(crate::teams::remove_member))
        .route("/api/teams/{team}/grants/{to}", put(crate::teams::grant).delete(crate::teams::revoke))
        .merge(directory())
}

fn directory() -> Router<Ctx> {
    use crate::directory as d;
    Router::new()
        .route("/api/admin/directory", get(d::list))
        .route("/api/admin/directory/people", post(d::add_person))
        .route("/api/admin/directory/people/{id}", patch(d::edit_person).delete(d::remove_person))
        .route("/api/admin/directory/areas", post(d::create_area))
        .route("/api/admin/directory/areas/{area}", patch(d::edit_area).delete(d::remove_area))
        .route("/api/admin/directory/areas/{area}/people/{person}", put(d::add_member).delete(d::remove_member))
        .route("/api/admin/directory/areas/{area}/areas/{member}", put(d::add_area).delete(d::remove_area_member))
}

fn work() -> Router<Ctx> {
    Router::new()
        .route("/api/items", get(items::list).post(items::create))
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
    crate::catalog::routes(crate::auth::routes()).merge(teams()).merge(work()).merge(crate::cli::routes())
        .route("/api/sessions/{id}", get(sessions::open))
        .route("/api/sessions/{id}/messages", post(sessions::send))
        .route("/api/sessions/{id}/respond", post(sessions::respond))
        .route("/api/sessions/{id}/stop", post(sessions::stop))
        .route("/api/sessions/{id}/jobs/{job}/stop", post(sessions::stop_job))
        .route("/api/sessions/{id}/side", post(sessions::side))
        .route("/api/sessions/{id}/open", post(crate::editor::open))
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
        .route("/api/applications", get(applications::list).post(applications::create))
        .route("/api/applications/{id}", put(applications::update).delete(applications::remove))
        .route(&lease::route(), get(lease::callback))
        .route(&crate::workspaces::route(), get(crate::workspaces::credentials))
        .route("/api/fs/dirs", get(folders::dirs))
        .route("/api/attachments", post(attachments::upload))
        .route("/api/attachments/{id}", get(attachments::download))
        .route("/api/artifacts/{id}", get(crate::artifacts::meta))
        .route("/api/artifacts/{id}/content", get(crate::artifacts::content))
        .route("/api/permissions", get(crate::permissions::get).put(crate::permissions::put))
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
        .route(crate::devices::STATUS, get(crate::devices::status))
        .route(crate::devices::PAIRING, post(crate::devices::pairing))
        .route(crate::devices::CLAIM, post(crate::devices::claim))
        .route(crate::devices::STREAM, get(crate::devices::stream))
        .route(crate::devices::REPLY, post(crate::devices::answer))
        .route(crate::devices::SIGN_IN, post(crate::devices::sign_in))
        .route(crate::devices::DEVICE, delete(crate::devices::forget))
        .route(crate::mcp::route(), post(crate::mcp::post).get(crate::mcp::other).delete(crate::mcp::ended))
        .route("/api/admin/audit", get(crate::audit::list))
        .route("/api/admin/audit/export", get(crate::audit::export))
        .route("/api/admin/audit/facets", get(crate::audit::facets))
        .route("/api/admin/audit/verify", get(crate::audit::verify))
        .route("/api/admin/people", get(crate::people::list).post(crate::auth::add_person))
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
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let after = query.get("after").map(String::as_str);
    if !crate::scope::shared_mode() {
        return ctx.live.response(after);
    }
    ctx.live.response_for(crate::scope::live_filter(&ctx, &person), after)
}

fn chosen_folder() -> Option<PathBuf> {
    Some(PathBuf::from(brand::server::ASSETS_DIR)).filter(|folder| folder.join("index.html").is_file())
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
    app.layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::auth::gate))
        .layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::error::localized))
        .layer(DefaultBodyLimit::max(MOST_BODY_BYTES))
        .layer(CompressionLayer::new())
        .layer(axum::middleware::from_fn(crate::access::logged))
        .with_state(ctx)
}
