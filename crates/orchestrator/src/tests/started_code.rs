use std::collections::HashMap;
use std::sync::Mutex;

use content::generation::{Generation, Pin, Pins};
use domain::effect::Effect;
use serde_json::json;

use super::*;

#[derive(Default)]
struct Kept(Mutex<HashMap<String, Pin>>);

impl Pins for Kept {
    fn pinned(&self, item: &str) -> std::result::Result<Option<Pin>, String> {
        Ok(self.0.lock().expect("pins").get(item).cloned())
    }

    fn stamp(&self, item: &str) -> std::result::Result<Option<String>, String> {
        Ok(self.0.lock().expect("pins").get(item).map(|pin| format!("{pin:?}")))
    }

    fn replace(&self, item: &str, pin: &Pin) -> std::result::Result<(), String> {
        self.0.lock().expect("pins").insert(item.to_owned(), pin.clone());
        Ok(())
    }

    fn pin(&self, item: &str, pin: &Pin) -> std::result::Result<Pin, String> {
        Ok(self.0.lock().expect("pins").entry(item.to_owned()).or_insert_with(|| pin.clone()).clone())
    }

    fn forget(&self, item: &str) -> std::result::Result<(), String> {
        self.0.lock().expect("pins").remove(item);
        Ok(())
    }
}

fn single(body: &str) -> String {
    format!(
        "import {{ workflow, step }} from \"sdk\";\nconst only = step({{ name: \"only\", async run(ctx) {{ {body} }} }});\nexport default workflow({{ name: \"coded\", steps: [only()] }});\n"
    )
}

async fn answered(kernel: &Handle, id: &ItemId) {
    let asks = |item: &domain::workflow::WorkItem| {
        let waits = item.effects.values().find(|entry| matches!(entry.request.effect, Effect::WaitHuman { .. }));
        waits.map(|entry| entry.request.key.step.clone())
    };
    let waiting = until(kernel, id, |item| asks(item).is_some() && item.waiting_human()).await;
    let step = asks(&waiting).expect("ask");
    kernel.human_input(id, &step, "ok", json!({})).expect("answer");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_other_code_runs_the_code_the_item_started_with() {
    let pins = Arc::new(Kept::default());
    content::generation::keep_pins(pins.clone());
    content::generation::loaded(at(2));
    let world = World::new();
    world.workflow("coded", &single(WAITS));
    let kernel = world.start().await;
    let id = kernel.create_item("coded", json!({ "title": "t" })).expect("item");
    until(&kernel, &id, domain::workflow::WorkItem::waiting_human).await;
    crash(kernel).await;
    assert_eq!(pins.pinned(&id.to_string()).expect("pins").expect("pinned").generation, at(2));

    world.workflow("coded", &single("await ctx.sleep(1); return ctx.pass({ by: \"novo\" });"));
    content::generation::loaded(at(3));
    let kernel = world.start().await;
    answered(&kernel, &id).await;
    assert_eq!(output(&ended(&kernel, &id).await)["data"]["by"], "antigo");
    assert!(eventually(|| pins.pinned(&id.to_string()).expect("pins").is_none().then_some(())).await.is_some());
    let fresh = kernel.create_item("coded", json!({ "title": "novo" })).expect("item");
    assert_eq!(output(&ended(&kernel, &fresh).await)["data"]["by"], "novo");
    crash(kernel).await;
}

fn at(packages: u64) -> Generation {
    Generation { packages, edits: 0, print: format!("p{packages}") }
}

const WAITS: &str = "await ctx.waitHuman([]); return ctx.pass({ by: \"antigo\" });";

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_is_behind_tries_again_by_itself_and_never_parks_the_item() {
    content::generation::keep_pins(Arc::new(Kept::default()));
    content::generation::loaded(at(5));
    let world = World::new();
    world.workflow("coded", &single("await ctx.sleep(400); return ctx.pass({ by: \"antigo\" });"));
    let kernel = world.start().await;
    let id = kernel.create_item("coded", json!({ "title": "t" })).expect("item");
    until(&kernel, &id, |item| !item.effects.is_empty()).await;
    crash(kernel).await;
    content::generation::loaded(at(4));
    let kernel = world.start().await;
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let behind = kernel.item(&id).expect("read").expect("item");
    assert!(behind.impediment.is_none() && !behind.is_ended(), "{:?}", behind.impediment);
    content::generation::loaded(at(5));
    assert_eq!(output(&ended(&kernel, &id).await)["data"]["by"], "antigo");
}

#[tokio::test(flavor = "multi_thread")]
async fn running_an_item_again_on_one_server_makes_the_one_that_holds_it_take_the_new_code() {
    let pins = Arc::new(Kept::default());
    content::generation::keep_pins(pins.clone());
    content::generation::loaded(at(1));
    let world = World::new();
    world.workflow("coded", &single(WAITS));
    let among = |name: &'static str| {
        move |config: &mut Config| {
            config.servers = Some(sync::Servers {
                holder: name.to_owned(),
                hold: std::time::Duration::from_secs(8),
                renew: std::time::Duration::from_millis(300),
                scan: std::time::Duration::from_millis(250),
            });
        }
    };
    let holder = world.start_with(among("one")).await;
    let id = holder.create_item("coded", json!({ "title": "t" })).expect("item");
    until(&holder, &id, domain::workflow::WorkItem::waiting_human).await;
    world.workflow("coded", &single(&WAITS.replace("antigo", "novo")));
    let other = world.start_with(among("two")).await;
    other.rerun(&id).await.expect("again");
    let taken = pins.pinned(&id.to_string()).expect("pins").expect("pinned");
    assert!(taken.modules.iter().any(|(_, text)| text.contains("novo")), "the new code is kept for the item");
    answered(&holder, &id).await;
    assert_eq!(output(&ended(&holder, &id).await)["data"]["by"], "novo");
    crash(other).await;
    crash(holder).await;
}
