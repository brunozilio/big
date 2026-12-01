use domain::said::{Said, together};
use orchestrator::mail::Going;

use crate::error::{ApiError, ApiResult};
use crate::sessions::Turn;
use crate::state::Ctx;

const WAKEUP: &str = "wakeup";

fn goes_on(ctx: &Ctx, spoken: &app::Spoken, session: &str) -> Option<bool> {
    if crate::messages::busy(ctx, session) {
        return None;
    }
    match ctx.backend.orchestrator.post().map_or(Going::Free, |post| post.going(session)) {
        Going::Free => Some(true),
        Going::Waiting => Some(false),
        Going::Busy => None,
        Going::Ended => {
            if let Err(error) = spoken.rests_for_good(session) {
                tracing::warn!(%error, session, "what was said in a task that ended still waits");
            }
            None
        }
    }
}

fn begun(ctx: &Ctx, session: &str, said: &[Said]) -> ApiResult<()> {
    let (told, shown) = together(said);
    let from = said.iter().all(|said| said.due.is_some()).then(|| WAKEUP.to_owned());
    let (model, effort) = match ctx.chats.last_used(session) {
        Some(used) => used,
        None => (crate::sessions::chosen_model(ctx, None)?, None),
    };
    crate::sessions::turn(ctx, session, Turn { text: &shown, marked: Some(&told), model, effort, from })
}

fn woken(ctx: &Ctx, spoken: &app::Spoken, session: &str) -> ApiResult<()> {
    let Some(wakeups) = goes_on(ctx, spoken, session) else { return Ok(()) };
    let said = spoken.take_to_wake(session, wakeups).map_err(ApiError::failed)?;
    if said.is_empty() { Ok(()) } else { begun(ctx, session, &said) }
}

pub fn wake(ctx: &Ctx) {
    let Some(spoken) = ctx.backend.client.spoken() else { return };
    let sessions = spoken.to_wake().unwrap_or_else(|error| {
        tracing::warn!(%error, "the messages no agent heard yet could not be read");
        Vec::new()
    });
    for session in sessions {
        if let Err(error) = woken(ctx, spoken, &session) {
            tracing::warn!(session, error = %error.message, "a message could not wake its conversation");
        }
    }
}
