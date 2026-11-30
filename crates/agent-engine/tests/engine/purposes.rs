use std::sync::{Arc, Mutex};

use agent_engine::Engine;
use agent_engine::model::scripted::ScriptedModel;
use agent_engine::sessions::{InMemorySessions, Sessions};
use agent_engine::transcript::{Block, Message};
use domain::model_roles::{FEATURES, Feature, role_key};
use domain::{EngineEvent, ModelProvider, PromptRequest, SessionCommand};
use serde_json::json;

use crate::{Source, finish, model, start};

const APART: &str = "other-sub:ot-mid";
const GROUP: &str = "other-sub:ot-big";
const CHORES: [(SessionCommand, Feature); 6] = [
    (SessionCommand::Title, Feature::Title),
    (SessionCommand::Suggest, Feature::Suggestion),
    (SessionCommand::Recap, Feature::Recap),
    (SessionCommand::Side, Feature::SideQuestion),
    (SessionCommand::Learn, Feature::Learning),
    (SessionCommand::Permissions, Feature::PermissionSuggestions),
];

struct Place {
    repo: tempfile::TempDir,
    home: tempfile::TempDir,
    models: serde_json::Value,
}

fn place(models: &serde_json::Value) -> Place {
    agent_engine::providers::install_fixtures();
    Place { repo: tempfile::tempdir().expect("repo"), home: tempfile::tempdir().expect("home"), models: models.clone() }
}

fn request(place: &Place) -> PromptRequest {
    let session = model().served_by(ModelProvider::new("maker-sub"));
    let mut request = PromptRequest::plain(place.repo.path().into(), "Look around", session);
    request.policy.reviewer = domain::Reviewer::Nobody;
    request.host.extensions.get_or_insert_with(Default::default).home = Some(place.home.path().into());
    let tiers = agent_engine::tiers::current();
    for (name, named) in place.models.as_object().into_iter().flatten() {
        let role = tiers.role_named(name).unwrap_or_else(|| panic!("{name} is a tier or a purpose"));
        request.session.roles.set(&role, named.as_str().map(str::to_owned));
    }
    request
}

fn ran(request: &PromptRequest, sessions: InMemorySessions, replies: Vec<Vec<Block>>) -> Vec<String> {
    let scripted = Arc::new(ScriptedModel::new(replies.into_iter().map(ScriptedModel::reply)));
    let engine = Engine::new(Arc::new(Source(Mutex::new(vec![Arc::clone(&scripted)]))), Arc::new(sessions));
    let events = finish(&start(&engine, request));
    assert!(matches!(events.last(), Some(EngineEvent::Completed { .. })), "{events:?}");
    scripted.asked().into_iter().map(|asked| asked.model).collect()
}

fn chore(request: &PromptRequest, command: SessionCommand) -> String {
    let mut request = request.clone();
    let sessions = InMemorySessions::default();
    let id = domain::SessionId("kept".into());
    let history = vec![Message::user("fix it"), Message::assistant(vec![Block::Text("Fixed.".into())])];
    sessions.save_for(&request.session.cwd, &id, &history).expect("save");
    request.session.resume = Some(id);
    request.session.command = Some(command);
    let asked = ran(&request, sessions, vec![vec![Block::Text("{\"title\": \"Login\"}".into())]]);
    asked[0].clone()
}

fn declared(source: &str) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("folder");
    let file = folder.path().join(content::declarations::MODEL_TIERS);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    std::fs::write(file, source).expect("tiers");
    assert_eq!(content::use_folder(folder.path().to_path_buf()), Ok(()), "one content folder per test process");
    folder
}

#[test]
fn each_session_chore_runs_on_the_model_the_session_gives_its_own_purpose() {
    for (command, feature) in CHORES {
        let place = place(&json!({ feature.name(): APART }));
        for (other, _) in CHORES {
            let wanted = if other == command { APART } else { "mk-small-2" };
            assert_eq!(chore(&request(&place), other), wanted, "{other:?} with {}", feature.name());
        }
    }
}

#[test]
fn each_session_chore_runs_on_the_tier_the_content_maps_its_purpose_to() {
    let words: Vec<String> = CHORES.iter().map(|(_, feature)| format!("{:?}", feature.name())).collect();
    let _folder = declared(&format!(
        r#"export const tiers = [{{ name: "main", session: true }}, {{ name: "small", purposes: ["background"] }},
          {{ name: "quick", purposes: [{}] }}];"#,
        words.join(", ")
    ));
    let place = place(&json!({ "quick": APART, "small": GROUP }));
    for (command, _) in CHORES {
        assert_eq!(chore(&request(&place), command), APART, "{command:?}");
    }
}

#[test]
fn a_purpose_not_mapped_falls_back_to_background_and_then_to_the_session_s_model() {
    let place_of_group = place(&json!({ "background": GROUP, "title": null }));
    for (command, _) in CHORES {
        assert_eq!(chore(&request(&place_of_group), command), GROUP, "{command:?}");
    }
    let _folder = declared(r#"export const tiers = [{ name: "main", session: true }];"#);
    let place = place(&json!({}));
    let mut alone = request(&place);
    alone.session.model = model();
    for (command, _) in CHORES {
        assert_eq!(chore(&alone, command), model().id, "{command:?}");
    }
}

#[test]
fn a_purpose_mapped_to_the_session_s_tier_leaves_background_for_the_others() {
    let _folder = declared(
        r#"export const tiers = [{ name: "main", session: true, purposes: ["recap"] }, { name: "small", purposes: ["background"] }];"#,
    );
    let place = place(&json!({}));
    assert_eq!(chore(&request(&place), SessionCommand::Recap), model().id);
    assert_eq!(chore(&request(&place), SessionCommand::Title), "mk-small-2");
}

#[test]
fn background_and_the_tier_s_name_reach_the_run_s_own_work() {
    for key in ["background", "small"] {
        let place = place(&json!({ key: GROUP }));
        assert_eq!(explored(&place, &request(&place)), GROUP, "{key}");
    }
}

fn explored(place: &Place, request: &PromptRequest) -> String {
    let agents = place.repo.path().join(brand::DIR).join("agents");
    std::fs::create_dir_all(&agents).expect("agents dir");
    let source = "export const spec = { name: \"searcher\", description: \"Searches.\", model: \"small\" };\nexport default `Search.`;";
    std::fs::write(agents.join("searcher.ts"), source).expect("agent");
    let call = Block::ToolUse {
        id: "agent".into(),
        name: "Agent".into(),
        input: json!({ "subagent_type": "searcher", "description": "look", "prompt": "Find it." }),
    };
    let says = |text: &str| vec![Block::Text(text.into())];
    ran(request, InMemorySessions::default(), vec![vec![call], says("Found."), says("Done.")])[1].clone()
}

fn reviewed(place: &Place, roles: &[(&str, &str)]) -> String {
    let mut request = request(place);
    request.policy.reviewer = domain::Reviewer::Model;
    for (role, named) in roles {
        request.session.roles.set(role, Some((*named).to_owned()));
    }
    let call = Block::ToolUse { id: "b".into(), name: "Bash".into(), input: json!({ "command": "touch made.txt" }) };
    let says = |text: &str| vec![Block::Text(text.into())];
    let replies = vec![vec![call], says("<severity>1</severity>"), says("Done.")];
    ran(&request, InMemorySessions::default(), replies)[1].clone()
}

#[test]
fn a_run_s_own_purpose_takes_its_own_model_then_background() {
    let name = Feature::PermissionReview.name();
    assert_eq!(reviewed(&place(&json!({ name: APART, "background": GROUP })), &[]), APART);
    assert_eq!(reviewed(&place(&json!({ "background": GROUP })), &[]), GROUP);
    assert_eq!(reviewed(&place(&json!({})), &[]), "mk-small-2");
    assert_eq!(reviewed(&place(&json!({ name: GROUP })), &[(&role_key(name), APART)]), APART);
}

fn stuck(request: &PromptRequest) -> Vec<String> {
    let failing = |at: usize| {
        vec![Block::ToolUse { id: format!("b{at}"), name: "Bash".into(), input: json!({ "command": "exit 1" }) }]
    };
    ran(request, InMemorySessions::default(), vec![failing(0), failing(1), failing(2), vec![Block::Text("Done.".into())]])
}

#[test]
fn a_stuck_agent_moves_to_the_model_of_its_purpose_and_never_to_background() {
    let own = model().id;
    let stays = vec![own.clone(); 4];
    let moved = [own.as_str(), own.as_str(), own.as_str(), APART];
    assert_eq!(stuck(&request(&place(&json!({ "background": GROUP })))), stays);
    assert_eq!(stuck(&request(&place(&json!({ "stuck": APART, "background": GROUP })))), moved);
    assert_eq!(stuck(&request(&place(&json!({ "stuck": own.as_str() })))), stays);
}

#[test]
fn a_stuck_agent_moves_to_the_tier_that_declares_its_purpose() {
    let _folder = declared(
        r#"export const tiers = [{ name: "main", session: true }, { name: "small", purposes: ["background"] }, { name: "strong", purposes: ["stuck"] }];"#,
    );
    let asked = stuck(&request(&place(&json!({ "strong": APART, "small": GROUP }))));
    assert_eq!(asked.last().map(String::as_str), Some(APART));
}

#[test]
fn an_unknown_purpose_in_the_content_is_told_and_nothing_fails() {
    let _folder = declared(
        r#"export const tiers = [{ name: "main", session: true }, { name: "small", purposes: ["background", "titels"] }];"#,
    );
    let place = place(&json!({ "title": APART }));
    assert_eq!(chore(&request(&place), SessionCommand::Title), APART);
    let notices = agent_engine::tiers::problems(&agent_engine::tiers::current());
    assert!(
        notices.iter().any(|notice| notice.contains("titels") && notice.contains("permission-review")),
        "{notices:?}"
    );
}

#[test]
fn every_feature_of_the_table_has_a_call_site_tested_with_its_own_purpose() {
    let in_a_run = [
        Feature::PermissionReview,
        Feature::FollowThrough,
        Feature::Reading,
        Feature::ScriptAdaptation,
        Feature::DeviceTools,
        Feature::Stuck,
    ];
    let mut tested: Vec<Feature> = CHORES.iter().map(|(_, feature)| *feature).chain(in_a_run).collect();
    tested.sort();
    let mut listed: Vec<Feature> = FEATURES.iter().map(|spec| spec.feature).collect();
    listed.sort();
    assert_eq!(tested, listed);
}
