use std::sync::Arc;
use std::time::{Duration, Instant};

use database::Claim;

use super::places::LINE;
use super::{DISCOVERY, Together};
use crate::discover::Discovery;
use crate::state::{Ctx, held};

const FORGET_EVERY: u32 = 200;
const FORGOTTEN_MS: i64 = 86_400_000;
const CLAIMED: [&str; 5] = ["place:", LINE, "flow:", "usage", crate::messages::WAKE];

fn stopped(ctx: &Ctx, lost: &[String]) {
    for session in lost {
        match ctx.chats.stop(session) {
            Ok(true) => tracing::warn!(session, "another server may answer this conversation now; its run stops here"),
            Ok(false) => {}
            Err(error) => tracing::warn!(session, message = %error.message, "a run could not be stopped"),
        }
        ctx.chats.forget(session);
    }
}

fn kept(ctx: &Ctx, together: &Arc<Together>) -> database::Result<()> {
    together.keyed();
    let asked = Instant::now();
    let standing = Claim::renew_all(together.store.database(), &together.id, together.lease_ms())?;
    together.store.renew_server_rows(&together.id, together.lease_ms()).map_err(shown)?;
    together.announce().map_err(database::Error::decode)?;
    together.keep_lines();
    let used = |session: &str| match session {
        DISCOVERY => !matches!(*held(&ctx.discovery), Discovery::Idle),
        session => ctx.chats.running(session) || ctx.chats.client(session).is_some(),
    };
    let lost = together.sweep(&standing, asked, &used);
    stopped(ctx, &lost);
    crate::browser_links::kept(ctx, together);
    Ok(())
}

pub fn rested(ctx: &Ctx) {
    let Some(together) = ctx.backend.peers.together() else { return };
    ctx.chats.release_rested();
    together.give_back(&|session| match session {
        DISCOVERY => !matches!(*held(&ctx.discovery), Discovery::Idle),
        session => ctx.chats.running(session),
    });
}

fn shown(error: store::Error) -> database::Error {
    database::Error::decode(error.to_string())
}

fn forgotten(together: &Together) {
    let rows = together.store.forget_server_rows().map(drop).map_err(|error| error.to_string());
    let claims = CLAIMED.iter().try_for_each(|prefix| {
        Claim::forget(together.store.database(), prefix, FORGOTTEN_MS).map(drop).map_err(|error| error.to_string())
    });
    let servers = Claim::forget_servers(together.store.database(), FORGOTTEN_MS).map(drop).map_err(|error| error.to_string());
    if let Err(error) = rows.and(claims).and(servers) {
        tracing::warn!(%error, "what lapsed was not cleared");
    }
}

pub async fn run(ctx: Ctx) {
    let Some(together) = ctx.backend.peers.together().cloned() else {
        let store = Arc::clone(&ctx.backend.store);
        let _ = tokio::task::spawn_blocking(move || store.forget_server_rows()).await;
        return;
    };
    let (lease, renew) = (together.timing.lease, together.timing.renew);
    let mut since = Instant::now();
    let mut turn = 0_u32;
    loop {
        tokio::time::sleep(renew).await;
        if ctx.drain.left() {
            return;
        }
        let asked = Instant::now();
        let (keeping, with) = (Arc::clone(&ctx), Arc::clone(&together));
        let left = lease.saturating_sub(since.elapsed()).max(Duration::from_millis(200));
        let kept = tokio::task::spawn_blocking(move || kept(&keeping, &with));
        match tokio::time::timeout(left, kept).await {
            Ok(Ok(Ok(()))) => since = asked,
            Ok(Ok(Err(error))) => tracing::warn!(%error, "what this server holds could not be renewed"),
            Ok(Err(_)) | Err(_) => tracing::warn!("what this server holds could not be renewed in time"),
        }
        if since.elapsed() + renew >= lease {
            stopped(&ctx, &together.forsaken());
        }
        turn = turn.wrapping_add(1);
        if turn.is_multiple_of(FORGET_EVERY) {
            let with = Arc::clone(&together);
            let _ = tokio::task::spawn_blocking(move || forgotten(&with)).await;
        }
    }
}
