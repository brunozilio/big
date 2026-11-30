use agent_engine::model::scripted::ScriptedModel;
use agent_engine::transcript::{Block, Message};
use domain::model_roles::Feature;
use serde_json::json;

use crate::{Rig, tool_use};

const APART: &str = "other-sub:ot-mid";
const GROUP: &str = "other-sub:ot-big";

const FEATURES: [Feature; 4] =
    [Feature::PermissionReview, Feature::FollowThrough, Feature::Reading, Feature::ScriptAdaptation];

fn says(text: &str) -> Vec<Block> {
    vec![Block::Text(text.into())]
}

const PAGES: &str = r#"export const spec = {
  name: "Pages", description: "Reads a page.", reader: { url: "url", lookingFor: "prompt" },
  input: { type: "object", properties: { url: { type: "string" }, prompt: { type: "string" } }, required: ["url", "prompt"] },
  profile: { effects: ["read"], risk: "low", reversible: true, untrusted: true, sensitive: false },
};
export async function execute() { return "Port 8080."; }"#;

const SCRIPT: &str = "export const spec = { name: 'one', tools: [] };\nexport async function run() { return 1; }";

fn prepared(feature: Feature) -> (Rig, Vec<Vec<Block>>) {
    let reviewer =
        if feature == Feature::PermissionReview { domain::Reviewer::Model } else { domain::Reviewer::Nobody };
    let mut rig = Rig::new(reviewer);
    rig.workspace.policy.web.small_pages_direct = false;
    rig.workspace.policy.follow_through = feature == Feature::FollowThrough;
    let replies = match feature {
        Feature::PermissionReview => {
            let call = tool_use("b", "Bash", json!({ "command": "touch made.txt" }));
            vec![vec![call], says("<severity>1</severity>"), says("Done.")]
        }
        Feature::FollowThrough => {
            let call = tool_use("b", "Bash", json!({ "command": "ls" }));
            let nudge = r#"{"verdict":"continue","nudge":"Run the tests."}"#;
            vec![vec![call], says("Listed. Now I'll run the tests."), says(nudge), says("All pass.")]
        }
        Feature::Reading => {
            let call = tool_use("p", "Pages", json!({ "url": "https://x.dev", "prompt": "the port" }));
            vec![vec![call], says("8080."), says("Done.")]
        }
        _ => {
            rig.workspace.policy.code_mode = domain::code_mode::Mode::Only;
            rig.workspace.session_id = format!("purposes-{}", rig.dir.path().display());
            let code = format!("return (await adaptScript({SCRIPT:?}, 'two')).notes");
            vec![vec![tool_use("r", "REPL", json!({ "code": code }))], says("No."), says("Done.")]
        }
    };
    (rig, replies)
}

fn utility_model(feature: Feature, mapped: &[(Feature, Option<&str>)], group: Option<&str>) -> String {
    let (mut rig, replies) = prepared(feature);
    agent_engine::providers::install_fixtures();
    rig.workspace.models.model = domain::ModelOption::new("m", "M").served_by(domain::ModelProvider::new("maker-sub"));
    rig.workspace.models.small_model = group.map(str::to_owned);
    rig.workspace.models.features =
        mapped.iter().map(|(feature, model)| (*feature, model.map(str::to_owned))).collect();
    let model = ScriptedModel::new(replies.into_iter().map(ScriptedModel::reply));
    let path = std::path::Path::new("Pages.ts");
    let pages = agent_engine::tools::script_tool::parse_source(path, PAGES.into(), true).expect("loads");
    rig.run_with(&model, &mut vec![Message::user("go")], vec![Box::new(pages)]).expect("run");
    let at = if feature == Feature::FollowThrough { 2 } else { 1 };
    model.asked()[at].model.clone()
}

#[test]
fn each_call_of_a_run_goes_to_its_own_purpose_s_model() {
    for feature in FEATURES {
        assert_eq!(utility_model(feature, &[(feature, Some(APART))], Some(GROUP)), APART, "{feature:?}");
        let others: Vec<_> =
            FEATURES.into_iter().filter(|other| *other != feature).map(|other| (other, Some(APART))).collect();
        assert_eq!(utility_model(feature, &others, Some(GROUP)), GROUP, "{feature:?}");
    }
}

#[test]
fn without_its_own_model_a_call_goes_to_the_group_s_and_then_to_the_session_s() {
    for feature in FEATURES {
        assert_eq!(utility_model(feature, &[], Some(GROUP)), GROUP, "{feature:?}");
        assert_eq!(utility_model(feature, &[], None), "m", "{feature:?}");
        assert_eq!(utility_model(feature, &[(feature, None)], Some(GROUP)), "m", "{feature:?} mapped to the session");
    }
}
