use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use domain::principal::{Principal, UserId};
use domain::tenancy::Owner;
use objects::{ATTACHMENTS, Access, Key, owner_marked};
use store::Store;
use store::ownership::ATTACHMENT;

use crate::error::ApiResult;

const DEEPEST: usize = 4;

fn person_of(store: &Store, owner: &str) -> ApiResult<Principal> {
    let user = UserId(owner.to_owned());
    let known = store.user(&user)?;
    Ok(known.unwrap_or(Principal { user, email: String::new(), name: String::new() }))
}

fn held_by(store: &Store, owner: &str) -> ApiResult<Option<String>> {
    Ok(match Owner::parse(owner) {
        Some(Owner::Service(_)) => store.service_owner(owner)?,
        _ => None,
    })
}

fn reaches(store: &Store, owner: &str, target: &str) -> ApiResult<bool> {
    if target.is_empty() {
        return Ok(false);
    }
    let mut reader = owner.to_owned();
    for _ in 0..DEEPEST {
        if reader == target {
            return Ok(true);
        }
        match Owner::parse(&reader) {
            None => return crate::scope::may_see_in(store, &person_of(store, &reader)?, target),
            Some(Owner::Org | Owner::Group(_)) => return Ok(held_by(store, target)?.as_deref() == Some(&reader)),
            Some(Owner::Service(_)) => match held_by(store, &reader)? {
                Some(held) => reader = held,
                None => return Ok(false),
            },
        }
    }
    Ok(false)
}

pub fn shown_to(store: &Store, person: &Principal, id: &str) -> ApiResult<String> {
    let owner = store.owner_of(ATTACHMENT, id)?;
    Ok(if sees_attachment(store, person.owner(), id)? { person.owner().to_owned() } else { owner })
}

pub fn sees_attachment(store: &Store, owner: &str, id: &str) -> ApiResult<bool> {
    let kept = store.owner_of(ATTACHMENT, id)?;
    if reaches(store, owner, &kept)? {
        return Ok(true);
    }
    if kept.is_empty() {
        return Ok(false);
    }
    for reader in store.attachment_readers(id)? {
        if reaches(store, owner, &reader)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn readable(store: &Store, key: &Key, owner: &str) -> ApiResult<bool> {
    let parts: Vec<&str> = key.as_str().split('/').collect();
    match parts.as_slice() {
        [space, id, _] if *space == ATTACHMENTS => sees_attachment(store, owner, id),
        [space, _, _, mark, ..] if *space == brand::browser::FILES_FOLDER.get() => match owner_marked(mark) {
            Some(kept) => reaches(store, owner, &kept),
            None => Ok(false),
        },
        _ => Ok(false),
    }
}

type Opened = Arc<dyn Fn() -> Result<Arc<Store>, String> + Send + Sync>;

pub struct Scoped {
    open: Opened,
    store: Mutex<Option<Arc<Store>>>,
}

impl std::fmt::Debug for Scoped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Scoped")
    }
}

impl Scoped {
    pub fn on(store: &Arc<Store>) -> Scoped {
        let kept = Arc::clone(store);
        Scoped { open: Arc::new(move || Ok(Arc::clone(&kept))), store: Mutex::new(Some(Arc::clone(store))) }
    }

    pub fn later(data: PathBuf) -> Scoped {
        let open = move || {
            let store = crate::boot::store(&data, &connectors::providers::all())?;
            crate::scope::load_claimed(&store);
            Ok(store)
        };
        Scoped { open: Arc::new(open), store: Mutex::new(None) }
    }

    fn opened(&self) -> Result<Arc<Store>, String> {
        let mut kept = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(store) = kept.as_ref() {
            return Ok(Arc::clone(store));
        }
        let store = (self.open)()?;
        *kept = Some(Arc::clone(&store));
        Ok(store)
    }
}

impl Access for Scoped {
    fn may_read(&self, key: &Key, owner: Option<&str>) -> Result<bool, String> {
        if !crate::scope::shared_mode() {
            return Ok(true);
        }
        let Some(owner) = owner else { return Ok(false) };
        readable(&*self.opened()?, key, owner).map_err(|error| error.message)
    }
}

#[cfg(test)]
mod tests {
    use domain::tenancy::GroupRole;

    use super::*;

    fn seen(store: &Store, owner: &str, key: &str) -> bool {
        readable(store, &Key::new(key).expect("key"), owner).expect("answer")
    }

    #[test]
    fn an_attachment_is_read_by_who_owns_it_by_who_it_was_shared_with_and_by_nobody_else() {
        let store = Store::in_memory(0).expect("store");
        let key = "attachments/ab/a.txt";
        store.attachment_uploaded("ab", "ana").expect("uploaded");
        assert!(seen(&store, "ana", key) && !seen(&store, "bia", key));
        store.set_member("a", &UserId("bia".into()), GroupRole::Member).expect("member");
        store.set_service_owner("service:workflow:entrega", "group:a").expect("workflow");
        store.set_service_owner("service:agent:dev", "group:a").expect("agent");
        store.set_service_owner("service:agent:other", "group:b").expect("other");
        store.set_service_owner("service:agent:ana", "ana").expect("hers");
        assert!(!seen(&store, "service:agent:dev", key));
        assert!(seen(&store, "service:agent:ana", key), "her own agent");
        store.share_attachment("ab", "service:workflow:entrega").expect("shared");
        for reader in ["service:agent:dev", "service:workflow:entrega", "bia", "group:a"] {
            assert!(seen(&store, reader, key), "{reader}");
        }
        assert!(!seen(&store, "service:agent:other", key) && !seen(&store, "caio", key));
        assert!(!seen(&store, "caio", "attachments/cd/b.txt"), "one nobody is recorded for");
        store.attachment_uploaded("ef", "ana").expect("uploaded");
        store.share_attachment("ef", "bia").expect("shared");
        assert!(store.abandon_attachment("ef").expect("given up"));
        assert!(!seen(&store, "bia", "attachments/ef/b.txt") && !seen(&store, "ana", "attachments/ef/b.txt"));
    }

    #[test]
    fn a_browser_file_is_read_by_its_owner_and_the_rest_of_the_storage_by_no_one() {
        let store = Store::in_memory(0).expect("store");
        let file = format!("{}/conversation/s-1/{}/ff/a.png", brand::browser::FILES_FOLDER.get(), objects::marked(Some("ana")));
        assert!(seen(&store, "ana", &file) && !seen(&store, "bia", &file));
        for key in ["artifacts/ab/meta.json", "tool-results/s-1/a.txt", "browser-files/old.png", "attachments/ab"] {
            assert!(!seen(&store, "ana", key), "{key}");
        }
    }
}
