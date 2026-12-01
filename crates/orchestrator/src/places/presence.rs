use store::fence::Claim;

use super::locked;
use super::names;
use crate::shared::Shared;

pub const DISK: &str = "disk/";

fn taken(shared: &Shared, servers: &sync::Servers) -> Result<Option<Claim>, String> {
    let disk = names::disk(&shared.config.data).map_err(|error| error.to_string())?;
    servers.take(&shared.store, &format!("{DISK}{disk}")).map_err(|error| error.to_string())
}

pub fn renewed(shared: &Shared, servers: &sync::Servers) {
    match taken(shared, servers) {
        Ok(claim) => *locked(&shared.places.present) = claim,
        Err(error) => tracing::warn!(error, "that this server is up could not be told to the others"),
    }
}

pub fn left(shared: &Shared) {
    if let Some(claim) = locked(&shared.places.present).take()
        && let Err(error) = shared.store.release_claim(&claim)
    {
        tracing::warn!(%error, "that this server left could not be told; its claim lapses by itself");
    }
}

pub fn alive(shared: &Shared, disk: &str) -> store::Result<bool> {
    let name = format!("{DISK}{disk}");
    Ok(shared.store.live_claims(&name)?.contains(&name))
}
