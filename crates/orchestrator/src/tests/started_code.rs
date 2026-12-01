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
async fn a_server_with_other_code_runs_the_code_the_item_started_with_and_none_before_it_has_the_content() {
    let pins = Arc::new(Kept::default());
    content::generation::keep_pins(pins.clone());
    let at = |packages: u64| Generation { packages, edits: 0, print: format!("p{packages}") };
    content::generation::loaded(at(2));
    let world = World::new();
    world.workflow("coded", &single("await ctx.waitHuman([]); return ctx.pass({ by: \"antigo\" });"));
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

    pins.pin("behind", &Pin { generation: at(9), modules: Vec::new() }).expect("pin");
    let refused = content::generation::started_with(pins.as_ref(), "behind", std::time::Duration::ZERO, || Ok(Vec::new()));
    assert!(refused.is_err_and(|why| why.contains("try again")));
}
