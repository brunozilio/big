use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use domain::principal::Principal;
use futures_util::stream::{self, Stream};
use screens::{Shown, Watching};
use serde_json::{Map, Value, json};

use crate::error::{ApiError, ApiResult, done, said};
use crate::sessions::{blocking, valid};
use crate::state::Ctx;

const KEEP_ALIVE: Duration = Duration::from_secs(10);
const SWEEP_EVERY: Duration = Duration::from_secs(5);

pub fn install(ctx: &Ctx) {
    let weak = Arc::downgrade(ctx);
    ctx.backend.screens.on_change(move |session, screens| {
        if let Some(shared) = weak.upgrade() {
            shared.live.session_screens(session, screens);
            crate::news::session(&shared, session);
        }
    });
}

pub async fn sweep_loop(ctx: Ctx) {
    let mut every = tokio::time::interval(SWEEP_EVERY);
    loop {
        every.tick().await;
        let screens = ctx.backend.screens.clone();
        let _ = tokio::task::spawn_blocking(move || screens.sweep(::screens::idle())).await;
    }
}

fn gone() -> ApiError {
    ApiError::missing(said(
        "This screen is no longer live.",
        "Esta pantalla ya no está en vivo.",
        "Esta tela não está mais ao vivo.",
    ))
}

fn told(before: &Shown, now: &Shown) -> Option<Value> {
    let mut event = Map::new();
    if now.frames != before.frames
        && let Some(frame) = &now.frame
    {
        let shown = json!({ "data": frame.data, "mime": frame.mime, "width": frame.width, "height": frame.height });
        event.insert("frame".into(), shown);
    }
    if now.title != before.title || now.place != before.place {
        event.insert("title".into(), json!(now.title));
        event.insert("place".into(), json!(now.place));
    }
    if now.pointer != before.pointer {
        event.insert("pointer".into(), json!(now.pointer));
    }
    if now.ended {
        event.insert("ended".into(), json!(true));
    }
    (!event.is_empty()).then_some(Value::Object(event))
}

fn following(watching: Watching) -> impl Stream<Item = Result<Event, Infallible>> {
    stream::unfold((watching, Shown::default(), true), |(mut watching, mut before, mut first)| async move {
        loop {
            if before.ended || (!first && watching.shown.changed().await.is_err()) {
                return None;
            }
            first = false;
            let now = watching.shown.borrow_and_update().clone();
            let event = told(&before, &now);
            before = now;
            if let Some(event) = event {
                return Some((Ok(Event::default().data(event.to_string())), (watching, before, first)));
            }
        }
    })
}

pub async fn watch(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Path((session, screen)): Path<(String, String)>,
) -> ApiResult<Response> {
    let watching = ctx.backend.screens.watch(valid(&session)?, &screen).ok_or_else(gone)?;
    let shown = Sse::new(following(watching)).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)).into_response();
    Ok(crate::auth::session::lasting(&ctx, &headers, shown))
}

pub async fn focus(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Path((session, screen)): Path<(String, String)>,
) -> ApiResult<Response> {
    let session = valid(&session)?.to_owned();
    blocking(move || {
        let focused = ctx.backend.screens.focus(&session, &screen, person.owner()).ok_or_else(gone)?;
        focused.map_err(|error| {
            tracing::warn!(error, "a live screen could not be focused");
            ApiError::missing(said(
                "The tab could not be brought to the front.",
                "No se pudo traer la pestaña al frente.",
                "Não foi possível trazer a aba para a frente.",
            ))
        })
    })
    .await?;
    Ok(done())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use screens::{Frame, Quality, Screens, Source};

    struct Quiet;

    impl Source for Quiet {
        fn watch(&self, _key: &str, _quality: Option<Quality>) {}

        fn focus(&self, _key: &str, _person: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn only_what_changed_is_told() {
        let before = Shown::default();
        assert_eq!(told(&before, &before), None);
        let named = Shown { title: "Home".into(), place: "x.test".into(), ..Shown::default() };
        assert_eq!(told(&before, &named), Some(json!({ "title": "Home", "place": "x.test" })));
        let ended = Shown { ended: true, ..named.clone() };
        assert_eq!(told(&named, &ended), Some(json!({ "ended": true })));
    }

    #[tokio::test]
    async fn the_stream_starts_with_what_is_shown_and_stops_when_the_screen_ends() {
        let screens = Screens::new();
        screens.used("browser", "k", "s", Arc::new(Quiet));
        let frame = Frame { data: "abc".into(), mime: "image/jpeg", width: 4, height: 3 };
        screens.frame("browser", "k", frame);
        let id = screens.of("s")[0].id.clone();
        let Some(watching) = screens.watch("s", &id) else { unreachable!() };
        let mut events = Box::pin(following(watching));
        assert!(events.next().await.is_some());
        screens.sweep(Duration::ZERO);
        assert!(events.next().await.is_some());
        assert!(events.next().await.is_none());
    }
}
