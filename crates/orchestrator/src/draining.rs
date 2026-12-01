use domain::workflow::ItemId;

use crate::api::Orchestrator;
use crate::error::Result;

pub fn claim_of(item: &ItemId) -> String {
    format!("{}{item}", crate::ownership::ITEM)
}

impl Orchestrator {
    pub fn adopt_no_more(&self) {
        if self.shared.config.servers.is_some() {
            self.shared.ownership.close();
            crate::capacity::withdraw(&self.shared);
        }
    }

    pub fn look_for_asks(&self) -> Result<()> {
        if self.shared.config.servers.is_some() {
            for item in self.shared.store.active_items()? {
                crate::asks::refresh(&self.shared, &item);
            }
        }
        Ok(())
    }
}
