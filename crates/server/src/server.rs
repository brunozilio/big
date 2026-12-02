use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};

use axum::Router;
use tokio::sync::mpsc;

use crate::backend::Backend;
use crate::chats::Chats;
use crate::live::Live;
use crate::flows::Flows;
use crate::stamps::Stamps;
use crate::state::{Ctx, Shared};

pub fn address_of(configured: &str) -> IpAddr {
    configured.trim().parse().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

pub fn bind(port: u16) -> std::io::Result<TcpListener> {
    let address = address_of(brand::server::BIND.get());
    let listener = match TcpListener::bind((address, port)) {
        Ok(listener) => listener,
        Err(error) if port != 0 => {
            tracing::warn!(%error, port, "the configured port is taken; another free one is used");
            TcpListener::bind((address, 0))?
        }
        Err(error) => return Err(error),
    };
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub fn app(backend: Backend, bundle: &'static [page::Asset], port: u16) -> (Router, Live) {
    let (router, ctx) = assembled(backend, bundle, port);
    (router, ctx.live.clone())
}

fn assembled(backend: Backend, bundle: &'static [page::Asset], port: u16) -> (Router, Ctx) {
    crate::ai_ways::install_gate();
    let (nudge, nudges) = mpsc::unbounded_channel();
    let flows = Flows::kept(&backend.peers);
    let ctx: Ctx = Arc::new(Shared {
        backend,
        live: Live::default(),
        stamps: Stamps::default(),
        chats: Chats::default(),
        watched: crate::watched::Watched::default(),
        flows,
        followed: Mutex::new(HashMap::new()),
        nudge,
        port,
        relayed: Mutex::default(),
        callbacks: Mutex::new(std::collections::HashSet::new()),
        bundle,
        discovery: Mutex::default(),
        usage: Mutex::default(),
        lines: crate::terminal::Lines::default(),
        drain: crate::drain::Drain::default(),
        ready: crate::ready::Seen::default(),
        news: crate::news::News::default(),
        runs: crate::cli::Runs::default(),
    });
    let weak = Arc::downgrade(&ctx);
    ctx.backend.orchestrator.watch(Arc::new(move |session, event| {
        if let Some(shared) = weak.upgrade() {
            shared.runs.session_told(session, event);
            crate::sessions::watched(&shared, session, event);
        }
    }));
    let weak = Arc::downgrade(&ctx);
    ctx.backend.orchestrator.occupied_by(Arc::new(move || {
        weak.upgrade().map_or(0, |shared| shared.chats.count() + shared.lines.working() + shared.chats.background())
    }));
    crate::browser_devices::scope(&ctx);
    crate::screens_view::install(&ctx);
    tokio::spawn(crate::screens_view::sweep_loop(Arc::clone(&ctx)));
    crate::browser_links::install(&ctx);
    crate::news::install(&ctx);
    crate::ai_routing::install(&ctx);
    crate::conversations::install(&ctx);
    tokio::spawn(crate::peers::run(Arc::clone(&ctx)));
    tokio::spawn(crate::ai_routing::usage_loop(Arc::clone(&ctx)));
    tokio::spawn(crate::pump::orchestrator_loop(Arc::clone(&ctx)));
    tokio::spawn(crate::pump::health_loop(Arc::clone(&ctx)));
    tokio::spawn(crate::reload::watch_loop(Arc::clone(&ctx)));
    tokio::spawn(crate::measure::tell_loop(Arc::clone(&ctx)));
    tokio::spawn(crate::messages::wake_loop(Arc::clone(&ctx)));
    tokio::spawn(crate::sessions::follow_loop(Arc::clone(&ctx), nudges));
    let resumed = Arc::clone(&ctx);
    tokio::spawn(async move {
        tokio::time::sleep(crate::sessions::RESUME_AFTER_RESTART).await;
        let runtime = tokio::runtime::Handle::current();
        let _ = tokio::task::spawn_blocking(move || {
            let _here = runtime.enter();
            crate::sessions::resume_interrupted(&resumed);
        })
        .await;
    });
    (crate::routes::router(Arc::clone(&ctx)), ctx)
}

pub async fn serve(
    listener: TcpListener,
    backend: Backend,
    bundle: &'static [page::Asset],
    ends: (impl std::future::Future<Output = ()> + Send + 'static, bool),
) -> std::io::Result<()> {
    let (stop, until_idle) = ends;
    let address: SocketAddr = listener.local_addr()?;
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let (router, ctx) = assembled(backend, bundle, address.port());
    let (stopped, on_stop) = tokio::sync::oneshot::channel::<()>();
    let serving = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(async move {
        tokio::select! {
            () = stop => {}
            () = idle(Arc::clone(&ctx), until_idle) => tracing::info!("nothing uses this server any more; it stops"),
        }
        crate::drain::drained(&ctx).await;
        let _ = stopped.send(());
    });
    let deadline = async move {
        match on_stop.await {
            Ok(()) => tokio::time::sleep(SHUTDOWN_GRACE).await,
            Err(_) => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        served = std::future::IntoFuture::into_future(serving) => served,
        () = deadline => Ok(()),
    }
}

async fn idle(ctx: Ctx, wanted: bool) {
    if !wanted {
        std::future::pending::<()>().await;
    }
    let mut quiet = std::time::Instant::now();
    let patience = idle_after();
    while quiet.elapsed() < patience {
        tokio::time::sleep(IDLE_LOOKED_EVERY.min(patience)).await;
        let looked = Arc::clone(&ctx);
        let used = tokio::task::spawn_blocking(move || used(&looked)).await.unwrap_or(true);
        if used {
            quiet = std::time::Instant::now();
        }
    }
}

fn used(ctx: &Ctx) -> bool {
    !ctx.lines.is_empty()
        || ctx.live.watched()
        || crate::cli::followed_by_someone()
        || ctx.backend.orchestrator.items().map_or(true, |items| items.iter().any(|item| item.live))
}

fn idle_after() -> std::time::Duration {
    std::time::Duration::from_secs(brand::server::IDLE_SECONDS.trim().parse().unwrap_or(120).max(1))
}

const IDLE_LOOKED_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listening_address_falls_back_to_the_loopback() {
        assert_eq!(address_of("0.0.0.0"), IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(address_of(""), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(address_of("nope"), IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
}
