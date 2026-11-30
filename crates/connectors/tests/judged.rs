use connectors::descriptor::ActionSpec;
use connectors::provider::Provider;
use connectors::scripted::ScriptedProvider;
use domain::operation::{Kind, Risk};
use domain::permission::{Allowed, Bounds, Call, Effect, Grant, PolicyContext, PolicyEngine, Remembered, Verdict};
use serde_json::json;

fn verdicts(effects: &[Effect]) -> Vec<Verdict> {
    let bounds = Bounds::of(Vec::new(), Vec::new());
    let remembered = Remembered::default();
    let listed = Allowed::of([Grant::Tool("t".into())]);
    let mut found = Vec::new();
    for mode in domain::PermissionMode::ALL {
        for allowed in [None, Some(&listed)] {
            for no_prompts in [false, true] {
                let call = Call { tool: "t", subject: "", effects };
                let cx = PolicyContext {
                    mode,
                    ceiling: None,
                    remembered: &remembered,
                    bounds: &bounds,
                    no_prompts,
                    allowed,
                };
                found.push(cx.settled(PolicyEngine::decide(&call, &cx), |reason| reason.kind().into()));
            }
        }
    }
    found
}

fn judged_anew(action: &ActionSpec) -> bool {
    let server = domain::mcp::connectors_server();
    let now: Vec<Effect> =
        action.declaration().operation(&server, &json!({})).map(Effect::Operation).into_iter().collect();
    let before: Vec<Effect> = if action.writes { vec![Effect::Remote { server }] } else { Vec::new() };
    verdicts(&now) != verdicts(&before)
}

const ACTIONS: &str = r#"import { alters, looks, object, read, write } from "sdk/connectors/contracts.ts";
const acting = (effects) => alters("medium", "compensate", { effects });
export function provider() {
  return { schema_version: 2, name: "Judged", capabilities: ["notes"], auth: { kind: "token", fields: [] },
    actions: [
      read("notes.list", object([]), object([]), looks(true, true)),
      write("notes.keep", object([]), object([]), "native", acting(["write"])),
      write("notes.pay", object([]), object([]), "native", acting(["write", "money"])),
      write("notes.send", object([]), object([]), "native", acting(["send-external"])),
    ] };
}
export function call() { return null; }
"#;

#[test]
fn an_action_is_judged_as_before_unless_it_declares_a_strict_effect() {
    let folder = tempfile::tempdir().expect("folder");
    std::fs::create_dir_all(folder.path().join("connectors/judged")).expect("dir");
    std::fs::write(folder.path().join("connectors/judged/index.ts"), ACTIONS).expect("index");
    let judged = ScriptedProvider::load_in(Some(folder.path()), "connectors/judged/index.ts").expect("loads");
    let changed: Vec<String> =
        judged.descriptor().actions.iter().filter(|action| judged_anew(action)).map(|found| found.name.clone()).collect();
    assert_eq!(changed, ["notes.pay", "notes.send"]);
}

#[test]
fn a_shipped_action_is_judged_anew_only_when_it_declares_a_strict_effect_or_risk() {
    for provider in connectors::scripted::discover() {
        for action in provider.descriptor().actions.iter().filter(|action| !action.hidden()) {
            let declared = action.profile.effects.iter().any(|kind| !matches!(kind, Kind::Read | Kind::Write));
            let strict = declared || action.profile.risk > Risk::Medium;
            assert!(strict || !judged_anew(action), "{}", action.name);
        }
    }
}
