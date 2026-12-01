use std::sync::Arc;

use store::Store;
use store::ownership::SESSION;

pub(crate) struct StoredReaders(pub Arc<Store>);

impl app::Readers for StoredReaders {
    fn everyone_reads_everything(&self) -> bool {
        !crate::scope::shared_mode()
    }

    fn principal(&self, owner: &str) -> String {
        self.0.service_owner(owner).ok().flatten().unwrap_or_else(|| owner.to_owned())
    }

    fn owner_of(&self, session: &str) -> Option<String> {
        self.0.recorded_owner(SESSION, session).ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use app::Readers;

    use super::*;

    #[test]
    fn an_agent_answers_for_who_holds_it_and_a_session_for_its_recorded_owner() {
        let store = Arc::new(Store::in_memory(0).expect("store"));
        store.ensure_service_owner("service:dev:1", "ana").expect("service");
        store.set_owner(SESSION, "s-1", "bia").expect("owned");
        let readers = StoredReaders(store);
        assert_eq!(readers.principal("service:dev:1"), "ana");
        assert_eq!(readers.principal("bia"), "bia");
        assert_eq!(readers.owner_of("s-1").as_deref(), Some("bia"));
        assert_eq!(readers.owner_of("s-2"), None);
        assert!(readers.everyone_reads_everything(), "one person alone");
    }
}
