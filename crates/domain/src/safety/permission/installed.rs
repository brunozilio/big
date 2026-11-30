use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use super::Allowed;
use super::Clock;
use super::reach::Reach;

type Saver = Arc<dyn Fn(&Allowed) + Send + Sync>;

static GLOBAL: LazyLock<RwLock<Option<Allowed>>> = LazyLock::new(RwLock::default);
static SAVER: LazyLock<RwLock<Option<Saver>>> = LazyLock::new(RwLock::default);
static CLOCK: LazyLock<RwLock<Option<Arc<dyn Clock>>>> = LazyLock::new(RwLock::default);

pub fn install(allowed: Allowed, saver: Saver, clock: Arc<dyn Clock>) {
    *SAVER.write().unwrap_or_else(PoisonError::into_inner) = Some(saver);
    *CLOCK.write().unwrap_or_else(PoisonError::into_inner) = Some(clock);
    *GLOBAL.write().unwrap_or_else(PoisonError::into_inner) = Some(allowed);
}

pub fn everything() -> Option<Allowed> {
    GLOBAL.read().unwrap_or_else(PoisonError::into_inner).clone()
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

pub fn change(apply: impl FnOnce(&mut Allowed)) -> Option<Allowed> {
    let changed = {
        let mut global = GLOBAL.write().unwrap_or_else(PoisonError::into_inner);
        let allowed = global.as_mut()?;
        apply(allowed);
        allowed.clone()
    };
    let saver = SAVER.read().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(saver) = saver {
        saver(&changed);
    }
    Some(changed)
}
