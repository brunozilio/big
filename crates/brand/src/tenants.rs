use std::sync::OnceLock;

static FORCED: OnceLock<bool> = OnceLock::new();

pub fn force(several: bool) {
    let _ = FORCED.set(several);
}

pub fn several() -> bool {
    FORCED.get().copied().unwrap_or_else(|| crate::auth::MODE.get().trim() == "shared")
}
