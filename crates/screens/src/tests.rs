use super::*;

#[derive(Default)]
struct Fake {
    watched: Mutex<Vec<(String, bool)>>,
}

impl Fake {
    fn told(&self) -> Vec<bool> {
        self.watched.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(_, on)| *on).collect()
    }
}

impl Source for Fake {
    fn watch(&self, key: &str, quality: Option<Quality>) {
        self.watched.lock().unwrap_or_else(PoisonError::into_inner).push((key.to_owned(), quality.is_some()));
    }

    fn focus(&self, key: &str, person: &str) -> Result<(), String> {
        Err(format!("{key} {person}"))
    }
}

fn frame(data: &str) -> Frame {
    Frame { data: data.into(), mime: "image/jpeg", width: 4, height: 3 }
}

#[test]
fn the_source_only_casts_while_somebody_watches() {
    let screens = Screens::new();
    let fake = Arc::new(Fake::default());
    screens.used("browser", "k", "s", fake.clone());
    assert!(fake.told().is_empty());
    let id = screens.of("s")[0].id.clone();
    let first = screens.watch("s", &id);
    let second = screens.watch("s", &id);
    assert_eq!(fake.told(), [true]);
    screens.used("browser", "k", "s", fake.clone());
    assert_eq!(fake.told(), [true, true]);
    drop(first);
    assert_eq!(fake.told(), [true, true]);
    drop(second);
    assert_eq!(fake.told(), [true, true, false]);
}

#[test]
fn a_screen_is_only_reached_through_its_own_conversation() {
    let screens = Screens::new();
    screens.used("browser", "k", "s", Arc::new(Fake::default()));
    let id = screens.of("s")[0].id.clone();
    assert!(screens.of("other").is_empty());
    assert!(screens.watch("other", &id).is_none());
    assert_eq!(screens.focus("other", &id, "ana"), None);
    assert_eq!(screens.focus("s", &id, "ana"), Some(Err("k ana".into())));
}

#[tokio::test]
async fn a_slow_watcher_gets_the_last_frame_and_the_end() {
    let screens = Screens::new();
    let fake = Arc::new(Fake::default());
    screens.used("browser", "k", "s", fake.clone());
    let id = screens.of("s")[0].id.clone();
    let mut watching = screens.watch("s", &id).unwrap_or_else(|| unreachable!());
    assert!(screens.frame("browser", "k", frame("one")));
    assert!(screens.frame("browser", "k", frame("two")));
    assert!(!screens.frame("browser", "unknown", frame("x")));
    assert!(screens.pointed("browser", "k", 0.5, 0.25));
    assert!(!screens.pointed("browser", "k", 1.5, 0.25));
    watching.shown.changed().await.unwrap_or_default();
    let shown = watching.shown.borrow_and_update().clone();
    assert_eq!(shown.frame.map(|frame| frame.data.clone()), Some("two".into()));
    assert_eq!((shown.frames, shown.pointer.map(|pointer| pointer.count)), (2, Some(1)));
    screens.sweep(Duration::ZERO);
    watching.shown.changed().await.unwrap_or_default();
    assert!(watching.shown.borrow().ended);
    drop(watching);
    assert_eq!(fake.told(), [true, false]);
}

#[test]
fn another_key_takes_the_place_of_the_screen_of_the_same_kind() {
    let screens = Screens::new();
    screens.used("browser", "run", "s", Arc::new(Fake::default()));
    let before = screens.of("s")[0].id.clone();
    screens.used("browser", "s", "s", Arc::new(Fake::default()));
    let now = screens.of("s");
    assert_eq!(now.len(), 1);
    assert_ne!(now[0].id, before);
}

#[test]
fn two_kinds_live_side_by_side_and_each_change_is_told() {
    let screens = Screens::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let told = Arc::clone(&seen);
    screens.on_change(move |session, list| {
        told.lock().unwrap_or_else(PoisonError::into_inner).push((session.to_owned(), list.len()));
    });
    screens.used("browser", "k", "s", Arc::new(Fake::default()));
    screens.used("desktop", "k", "s", Arc::new(Fake::default()));
    screens.used("browser", "k", "s", Arc::new(Fake::default()));
    screens.sweep(Duration::from_secs(60));
    assert_eq!(screens.of("s").len(), 2);
    screens.sweep(Duration::ZERO);
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen[..2], [("s".to_owned(), 1), ("s".to_owned(), 2)]);
    assert_eq!(seen.last(), Some(&("s".to_owned(), 0)));
}

#[test]
fn a_watched_screen_that_went_still_is_asked_for_again() {
    let screens = Screens::new();
    let fake = Arc::new(Fake::default());
    screens.used("browser", "k", "s", fake.clone());
    let later = Duration::from_secs(60);
    screens.sweep(later);
    assert!(fake.told().is_empty(), "nobody watches");
    let id = screens.of("s")[0].id.clone();
    let watching = screens.watch("s", &id);
    screens.frame("browser", "k", frame("one"));
    screens.sweep(later);
    assert_eq!(fake.told(), [true], "it moved since the last look");
    screens.sweep(later);
    assert_eq!(fake.told(), [true, true]);
    drop(watching);
    screens.sweep(later);
    assert_eq!(fake.told(), [true, true, false]);
}
