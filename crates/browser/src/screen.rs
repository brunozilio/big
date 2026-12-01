use std::sync::Arc;
use std::time::Duration;

use screens::{Frame, Quality, Source};
use serde_json::{Value, json};

use crate::hub::Hub;

pub const KIND: &str = "browser";
pub const FOCUS: &str = "screen_focus";
const FOCUS_WAIT: Duration = Duration::from_secs(5);
const LONGEST_TEXT: usize = 300;

struct Cast {
    hub: Hub,
    device: String,
}

pub fn source(hub: &Hub, device: &str) -> Arc<dyn Source> {
    Arc::new(Cast { hub: hub.clone(), device: device.to_owned() })
}

impl Source for Cast {
    fn watch(&self, key: &str, quality: Option<Quality>) {
        let message = match quality {
            Some(quality) => json!({
                "type": "watch", "screen": "start", "session": key,
                "width": quality.width, "height": quality.height, "quality": quality.quality,
                "framesPerSecond": quality.frames_per_second, "inFlight": quality.in_flight,
            }),
            None => stop(key),
        };
        self.hub.post(&self.device, &message);
    }

    fn focus(&self, key: &str, person: &str) -> Result<(), String> {
        if !self.hub.may_focus(&self.device, person) {
            return Err(crate::hub::DISCONNECTED.to_owned());
        }
        let asked = json!({ "type": "call", "session": key, "tool": FOCUS, "input": {}, "standalone": true, "sites": [] });
        let answer = self.hub.call(&self.device, asked, FOCUS_WAIT)?;
        if answer["isError"] == true {
            return Err(answer["content"][0]["text"].as_str().unwrap_or_default().to_owned());
        }
        Ok(())
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().chars().take(LONGEST_TEXT).collect()
}

fn size(value: &Value) -> u32 {
    value.as_f64().filter(|size| (1.0..=100_000.0).contains(size)).map_or(0, |size| size.round() as u32)
}

pub fn received(hub: &Hub, device: &str, message: &Value) {
    let Some(key) = message["session"].as_str() else { return };
    if hub.casting(key).as_deref() != Some(device) {
        if let Some(server) = hub.caster(key, device) {
            hub.pass_screen(&server, device, message);
        }
        return;
    }
    if shown(hub, device, message) && message["data"].is_string() {
        hub.post(device, &ack(message));
    }
}

pub fn ack(message: &Value) -> Value {
    json!({ "type": "watch", "screen": "ack", "session": message["session"], "seq": message["seq"] })
}

pub fn stop(key: &str) -> Value {
    json!({ "type": "watch", "screen": "stop", "session": key })
}

pub fn shown(hub: &Hub, device: &str, message: &Value) -> bool {
    let Some(key) = message["session"].as_str().filter(|key| hub.casting(key).as_deref() == Some(device)) else {
        return false;
    };
    let Some(screens) = hub.screens() else { return false };
    if let Some(data) = message["data"].as_str() {
        screens.frame(
            KIND,
            key,
            Frame {
                data: data.to_owned(),
                mime: "image/jpeg",
                width: size(&message["width"]),
                height: size(&message["height"]),
            },
        );
    }
    if message["title"].is_string() {
        screens.named(KIND, key, &text(&message["title"]), &text(&message["place"]));
    }
    if let Some((x, y)) = message["pointer"]["x"].as_f64().zip(message["pointer"]["y"].as_f64()) {
        screens.pointed(KIND, key, x, y);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::BrowserInfo;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    fn info(device: &str) -> BrowserInfo {
        BrowserInfo { device_id: device.into(), name: device.into(), platform: String::new(), version: String::new() }
    }

    fn sent(inbox: &mut UnboundedReceiver<String>) -> Value {
        serde_json::from_str(&inbox.try_recv().unwrap_or_default()).unwrap_or_default()
    }

    #[test]
    fn frames_count_only_from_the_browser_the_conversation_uses() {
        let hub = Hub::new();
        let screens = screens::Screens::new();
        hub.showing(screens.clone());
        let (a, mut inbox) = unbounded_channel();
        hub.link(info("a"), a);
        hub.used_by("k", "a");
        let id = screens.of("k")[0].id.clone();
        let watching = screens.watch("k", &id);
        let started = sent(&mut inbox);
        assert_eq!((started["type"].as_str(), started["screen"].as_str()), (Some("watch"), Some("start")));
        let frame = json!({ "type": "screen", "session": "k", "seq": 1, "data": "abc", "width": 10, "height": 5 });
        received(&hub, "b", &frame);
        assert!(inbox.try_recv().is_err());
        received(&hub, "a", &frame);
        received(&hub, "a", &json!({ "session": "k", "title": "Home", "place": "x.test", "pointer": { "x": 0.5, "y": 0.5 } }));
        assert_eq!(sent(&mut inbox), json!({ "type": "watch", "screen": "ack", "session": "k", "seq": 1 }));
        let shown = watching.as_ref().map(|watching| watching.shown.borrow().clone()).unwrap_or_default();
        assert_eq!((shown.frames, shown.title.as_str(), shown.place.as_str()), (1, "Home", "x.test"));
        drop(watching);
        assert_eq!(sent(&mut inbox)["screen"], "stop");
    }

    struct Passed(std::sync::Mutex<Vec<(String, Value)>>);

    impl crate::Elsewhere for Passed {
        fn linked(&self, _: &BrowserInfo, _: Option<&str>) {}
        fn unlinked(&self, _: &str) {}
        fn browsers(&self) -> Vec<(BrowserInfo, Option<String>)> {
            Vec::new()
        }
        fn call(&self, _: &str, _: &Value, _: Duration) -> Option<Result<Value, String>> {
            None
        }
        fn tell(&self, _: &str, _: &Value) -> bool {
            false
        }
        fn pair(&self, _: &str, _: &str, _: Duration, _: &crate::Paired) -> usize {
            0
        }
        fn unpair(&self, _: &str) {}
        fn screen(&self, server: &str, _: &str, message: &Value) {
            self.0.lock().expect("passed").push((server.to_owned(), message.clone()));
        }
        fn captured(&self, _: &str, _: &Value) -> bool {
            false
        }
        fn take_captured(&self, _: &str) -> Option<Value> {
            None
        }
    }

    #[test]
    fn frames_go_to_the_server_that_last_asked_to_show_them_and_only_it_stops_them() {
        let hub = Hub::new();
        let passed = Arc::new(Passed(std::sync::Mutex::default()));
        hub.among(Arc::clone(&passed) as Arc<dyn crate::Elsewhere>);
        let (a, mut inbox) = unbounded_channel();
        hub.link(info("a"), a);
        let start = json!({ "type": "watch", "screen": "start", "session": "k" });
        assert!(hub.tell_for("one", "a", &start) && hub.tell_for("two", "a", &start));
        let frame = json!({ "type": "screen", "session": "k", "seq": 1, "data": "x" });
        received(&hub, "b", &frame);
        received(&hub, "a", &frame);
        let got = std::mem::take(&mut *passed.0.lock().expect("passed"));
        assert_eq!(got, [("two".to_owned(), frame.clone())]);
        while inbox.try_recv().is_ok() {}
        assert!(hub.tell_for("one", "a", &stop("k")));
        assert!(inbox.try_recv().is_err(), "a server that no longer shows it does not stop the one that does");
        hub.tell_for("two", "a", &stop("k"));
        assert_eq!(sent(&mut inbox)["screen"], "stop");
        received(&hub, "a", &frame);
        assert!(passed.0.lock().expect("passed").is_empty());
        hub.showing(screens::Screens::new());
        hub.tell_for("two", "a", &start);
        hub.used_by("k", "a");
        received(&hub, "a", &frame);
        assert!(passed.0.lock().expect("passed").is_empty(), "the agent came to run here");
    }

    #[test]
    fn a_prompt_withdrawn_before_it_arrives_is_not_shown() {
        let hub = Hub::new();
        let (a, mut inbox) = unbounded_channel();
        hub.link(info("a"), a);
        hub.unpair("p1");
        assert!(hub.pair_asked("s", "p1", Duration::from_secs(30)).is_err());
        assert!(inbox.try_recv().is_err());
        let (asking, waiting) = (hub.clone(), std::time::Instant::now());
        let pairing = std::thread::spawn(move || asking.pair_asked("s", "p2", Duration::from_secs(30)));
        while inbox.try_recv().is_err() {
            assert!(waiting.elapsed() < Duration::from_secs(10));
        }
        hub.unpair("p2");
        assert!(pairing.join().expect("joined").is_err());
        assert!(waiting.elapsed() < Duration::from_secs(10));
        assert_eq!(sent(&mut inbox)["type"], "pair_ended");
    }

    #[test]
    fn a_first_run_is_shown_in_the_conversation_it_opened() {
        let hub = Hub::new();
        let screens = screens::Screens::new();
        hub.showing(screens.clone());
        hub.named("run", Some("conversation"));
        hub.used_by("run", "a");
        assert_eq!(screens.of("conversation").len(), 1);
        assert!(screens.of("run").is_empty());
        hub.named("run", None);
        assert_eq!(hub.conversation("run"), "run");
    }

    #[test]
    fn only_the_owner_of_the_browser_focuses_its_tab() {
        let hub = Hub::new();
        let (a, _inbox) = unbounded_channel();
        hub.link_owned(info("a"), Some("ana".into()), a);
        assert!(hub.may_focus("a", "ana"));
        assert!(!hub.may_focus("a", "bia"));
        assert!(!hub.may_focus("gone", "ana"));
    }
}
