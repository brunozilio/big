use std::sync::Arc;
use std::time::Duration;

use domain::mail::{Letter, Mail as _};
use orchestrator::mail::{Post, Waking};

use crate::error::{ApiError, ApiResult};
use crate::sessions::Turn;
use crate::state::Ctx;

const POLL: Duration = Duration::from_secs(1);

pub const WAKE: &str = "wake:";

fn begun(ctx: &Ctx, waking: &Waking, letters: &[Letter]) -> ApiResult<()> {
    let session = waking.session.as_str();
    let notices: Vec<domain::inbox::Notice> = letters.iter().map(Letter::notice).collect();
    let text = domain::inbox::as_message(&notices);
    let from = notices.first().map(|notice| notice.source.clone());
    let (model, effort) = crate::sessions::last_used(ctx, session)?;
    orchestrator::mail::exposed(session, letters).map_err(ApiError::failed)?;
    crate::sessions::turn(ctx, session, Turn { text: &text, marked: None, model, effort, from })
}

pub(crate) fn busy(ctx: &Ctx, session: &str) -> bool {
    ctx.chats.running(session)
        || crate::sessions::kept_away(ctx, session)
        || !crate::sessions::kernel_asks(ctx, session).is_empty()
        || ctx.backend.orchestrator.runs_session(session).unwrap_or(true)
}

enum Woken {
    Begun,
    Nothing,
    Refused,
}

fn wake(ctx: &Ctx, post: &Arc<Post>, waking: &Waking) -> Woken {
    let holder = uuid::Uuid::new_v4().to_string();
    let letters = post.taken(&waking.address, &holder);
    if letters.is_empty() {
        return Woken::Nothing;
    }
    if !post.may_wake(&waking.address) {
        post.released(&holder);
        return Woken::Refused;
    }
    match begun(ctx, waking, &letters) {
        Ok(()) => {
            let ids: Vec<String> = letters.into_iter().map(|letter| letter.id).collect();
            post.read(&holder, &ids);
            Woken::Begun
        }
        Err(error) => {
            tracing::warn!(session = %waking.session, error = %error.message, "a message could not wake its conversation");
            post.not_woken(&waking.address);
            post.released(&holder);
            Woken::Refused
        }
    }
}

fn tried(ctx: &Ctx, post: &Arc<Post>, waking: &Waking) -> store::Result<()> {
    if busy(ctx, &waking.session) {
        return Ok(());
    }
    let store = &ctx.backend.store;
    let (name, holder) = (format!("{WAKE}{}", waking.address), uuid::Uuid::new_v4().to_string());
    let hold = i64::try_from(app::wake_again().as_millis()).unwrap_or(i64::MAX);
    let Some(turn) = store.take_claim(&name, &holder, hold)? else { return Ok(()) };
    match wake(ctx, post, waking) {
        Woken::Begun | Woken::Nothing => store.release_claim(&turn),
        Woken::Refused => Ok(()),
    }
}

fn look(ctx: &Ctx) {
    if ctx.drain.began() {
        return;
    }
    ctx.chats.release_idle();
    if ctx.backend.orchestrator.full() {
        return;
    }
    crate::unheard::wake(ctx);
    let Some(post) = ctx.backend.orchestrator.post().cloned() else { return };
    let awaited = post.to_wake();
    if awaited.is_empty() {
        return;
    }
    let waits = match ctx.backend.store.live_claims(WAKE) {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "the conversations that wait to be woken could not be read");
            return;
        }
    };
    for waking in awaited {
        if waits.contains(&format!("{WAKE}{}", waking.address)) {
            continue;
        }
        if let Err(error) = tried(ctx, &post, &waking) {
            tracing::warn!(session = %waking.session, %error, "a conversation could not be woken now");
        }
    }
}

pub async fn wake_loop(ctx: Ctx) {
    loop {
        tokio::time::sleep(POLL).await;
        let looked = Arc::clone(&ctx);
        if let Err(error) = tokio::task::spawn_blocking(move || look(&looked)).await {
            tracing::error!(%error, "the conversations could not be looked at for messages");
        }
    }
}
