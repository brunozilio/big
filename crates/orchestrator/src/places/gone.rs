use store::{LostWork, Way, WorkPlace};

use super::open::Unopened;
use super::presence;
use super::repository::retry;
use super::spec::Spec;
use crate::agent::Failure;
use crate::shared::Shared;

pub fn since(row: &WorkPlace) -> Option<i64> {
    row.work.saved_at.or((row.number > 0).then_some(row.at))
}

pub fn lost(spec: &Spec, row: &WorkPlace, disk: &str, there: bool) -> Option<LostWork> {
    if row.disk == disk && there {
        return None;
    }
    let why = match &row.work.unsaved {
        Some(why) => why.clone(),
        None if row.work.open || row.number == 0 => crate::texts::server_gone(spec.language).to_owned(),
        None if row.work.accepted == Some(Way::Fresh) => crate::texts::save_missing(spec.language).to_owned(),
        None => return None,
    };
    let since = if row.work.accepted == Some(Way::Fresh) { None } else { since(row) };
    Some(LostWork { since, at: crate::shared::now_ms(), why })
}

pub fn settled(shared: &Shared, spec: &Spec, row: &WorkPlace, disk: &str) -> Result<(), Unopened> {
    let Some(why) = row.work.unsaved.as_ref().filter(|_| row.work.accepted.is_none()) else { return Ok(()) };
    if row.work.lasting {
        let way = if row.number > 0 { Way::Last } else { Way::Fresh };
        return Err(Unopened::Offered(why.clone(), way));
    }
    let alive = row.disk != disk && presence::alive(shared, &row.disk).map_err(|error| retry(error.to_string()))?;
    if alive {
        let told = crate::texts::work_elsewhere(spec.language, &spec.name, why);
        return Err(Unopened::Wait(Failure::Blocked(told)));
    }
    Ok(())
}
