use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use super::Allowed;
use super::Clock;
use super::reach::Reach;

type Saver = Arc<dyn Fn(&Allowed) + Send + Sync>;

pub type Change<'a> = &'a mut (dyn FnMut(&mut Allowed) -> bool + Send);

pub trait Shelf: Send + Sync {
    fn everything(&self) -> Allowed;
    fn change(&self, mended: bool, apply: Change<'_>) -> Option<Allowed>;
}

static SHELF: LazyLock<RwLock<Option<Arc<dyn Shelf>>>> = LazyLock::new(RwLock::default);
static CLOCK: LazyLock<RwLock<Option<Arc<dyn Clock>>>> = LazyLock::new(RwLock::default);

struct Held {
    allowed: RwLock<Allowed>,
    saver: Saver,
}

impl Shelf for Held {
    fn everything(&self) -> Allowed {
        self.allowed.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn change(&self, _mended: bool, apply: Change<'_>) -> Option<Allowed> {
        let (changed, written) = {
            let mut allowed = self.allowed.write().unwrap_or_else(PoisonError::into_inner);
            let written = apply(&mut allowed);
            (allowed.clone(), written)
        };
        if written {
            (self.saver)(&changed);
        }
        Some(changed)
    }
}

pub fn install(allowed: Allowed, saver: Saver, clock: Arc<dyn Clock>) {
    install_shelf(Arc::new(Held { allowed: RwLock::new(allowed), saver }), clock);
}

pub fn install_shelf(shelf: Arc<dyn Shelf>, clock: Arc<dyn Clock>) {
    *CLOCK.write().unwrap_or_else(PoisonError::into_inner) = Some(clock);
    *SHELF.write().unwrap_or_else(PoisonError::into_inner) = Some(shelf);
}

fn shelf() -> Option<Arc<dyn Shelf>> {
    SHELF.read().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn everything() -> Option<Allowed> {
    shelf().map(|shelf| shelf.everything())
}

pub fn global() -> Option<Allowed> {
    within(&Reach::default())
}

pub fn now() -> Option<u64> {
    CLOCK.read().unwrap_or_else(PoisonError::into_inner).as_ref().map(|clock| clock.now_ms())
}

pub fn within(reach: &Reach) -> Option<Allowed> {
    everything().zip(now()).map(|(allowed, now)| allowed.live(now, reach))
}

pub fn change(apply: impl FnOnce(&mut Allowed) + Send) -> Option<Allowed> {
    let mut apply = Some(apply);
    settle(false, &mut |allowed| {
        if let Some(apply) = apply.take() {
            apply(allowed);
        }
        true
    })
}

pub fn settle(mended: bool, apply: Change<'_>) -> Option<Allowed> {
    shelf()?.change(mended, apply)
}
