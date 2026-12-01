use std::sync::atomic::Ordering;

use domain::mail::{Letter, Mail, Me, Outgoing};
use serde_json::json;

use super::servers::{Cloud, HUMAN, scenarios, single, soon};
use super::*;

const WORKS_THEN_WAITS: &str = r#"
import { workflow, step, actions } from "sdk";
const work = step({ name: "work", async run(ctx) {
  const done = await ctx.agent("worker", "faça");
  await ctx.waitHuman([actions(["approve"])]);
  return ctx.pass({ session: done.session });
} });
export default workflow({ name: "NAME", MESSAGES steps: [work()] });
"#;

fn works(name: &str, messages: &str) -> String {
    WORKS_THEN_WAITS.replace("NAME", name).replace("MESSAGES", messages)
}

fn me(item: &ItemId) -> Me {
    Me { item: Some(item.to_string()), circle: vec!["local".into()], ..Me::default() }
}

fn post(kernel: &Handle) -> Arc<crate::mail::Post> {
    Arc::clone(kernel.post().expect("messages"))
}

fn send(kernel: &Handle, from: &ItemId, to: &str, text: &str) -> Result<String, String> {
    post(kernel).send(&me(from), &Outgoing { to, text, reply_to: None })
}

fn texts(letters: &[Letter]) -> Vec<&str> {
    letters.iter().map(|letter| letter.text.as_str()).collect()
}

scenarios!(
    two_tasks_on_two_servers_find_each_other_and_talk_once,
    a_workflow_sends_a_message_and_waits_for_the_answer,
    an_answer_that_came_before_the_wait_is_heard,
    a_message_that_arrives_while_the_agent_works_is_read_before_its_step_ends,
    a_task_that_ended_refuses_and_the_unread_message_goes_back,
    a_workflow_declares_who_it_talks_to_and_whether_it_wakes,
);

async fn two_tasks_on_two_servers_find_each_other_and_talk_once(cloud: &Cloud) {
    cloud.world.workflow("flow", &works("flow", ""));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let login = a.kernel.create_item("flow", json!({ "title": "Login" })).expect("login");
    let reset = b.kernel.create_item("flow", json!({ "title": "Password reset" })).expect("reset");
    for id in [&login, &reset] {
        until(&a.kernel, id, WorkItem::waiting_human).await;
    }
    let listed = post(&a.kernel).others(&me(&login), "reset").expect("listed");
    assert_eq!((listed.len(), listed[0].id.as_str(), listed[0].state.as_str()), (1, reset.as_str(), "waiting"));
    send(&a.kernel, &login, "password reset", "which branch?").expect("by the title the person gave");

    let waking = soon(|| post(&b.kernel).to_wake().into_iter().find(|found| found.address == reset.to_string())).await;
    assert!(!waking.session.is_empty(), "the conversation of its last agent");
    let (first, second) = (post(&a.kernel).taken(reset.as_str(), "h1"), post(&b.kernel).taken(reset.as_str(), "h2"));
    assert_eq!(first.len() + second.len(), 1, "one of them reads it");
    let letter = first.into_iter().chain(second).next().expect("letter");
    assert_eq!(letter.from, login.as_str());
    let shown = letter.notice();
    assert!(domain::inbox::as_message(&[shown]).contains(&format!("message=\"{}\"", letter.id)));

    let long = send(&b.kernel, &reset, login.as_str(), &"x".repeat(64 * 1024 + 1));
    assert!(long.is_err_and(|why| why.contains("shorter")), "a message has a limit");

    let back = Outgoing { to: &letter.from, text: "feature/reset", reply_to: Some(&letter.id) };
    post(&b.kernel).send(&me(&reset), &back).expect("answered");
    let answer = post(&a.kernel).taken(login.as_str(), "h3");
    assert_eq!((texts(&answer), answer[0].reply_to.as_deref()), (vec!["feature/reset"], Some(letter.id.as_str())));
    assert!(post(&b.kernel).taken(login.as_str(), "h4").is_empty());
    let stranger = Me { item: None, session: "s-x".into(), owner: Some("bia".into()), ..Me::default() };
    assert!(post(&a.kernel).others(&stranger, "").expect("listed").is_empty(), "another person sees nothing");
    let out = Outgoing { to: login.as_str(), text: "hi", reply_to: None };
    assert!(post(&a.kernel).send(&stranger, &out).is_err(), "nor writes");
}

const ASKS: &str = r#"
  await ctx.message(ctx.item.input.to, "qual branch?");
  const answer = await ctx.received({ from: ctx.item.input.to });
  return ctx.pass({ told: answer.data.text });"#;

async fn a_workflow_sends_a_message_and_waits_for_the_answer(cloud: &Cloud) {
    cloud.world.workflow("human", &single("human", HUMAN));
    cloud.world.workflow("asks", &single("asks", ASKS));
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let reset = b.kernel.create_item("human", json!({ "title": "Reset" })).expect("reset");
    let login = a.kernel.create_item("asks", json!({ "title": "Login", "to": reset })).expect("login");
    let asked = soon(|| {
        let found = post(&b.kernel).taken(reset.as_str(), "h");
        (!found.is_empty()).then_some(found)
    })
    .await;
    assert_eq!(texts(&asked), ["qual branch?"]);
    send(&b.kernel, &reset, login.as_str(), "feature/reset").expect("answered");
    let item = ended(&a.kernel, &login).await;
    assert_eq!(item.step("only", Some("main")).or(item.steps.last()).expect("step").output["told"], "feature/reset");
    assert!(post(&a.kernel).taken(login.as_str(), "late").is_empty(), "the wait read it");
}

async fn an_answer_that_came_before_the_wait_is_heard(cloud: &Cloud) {
    let late = r#"
  await ctx.sleep(1500);
  const told = await ctx.received({});
  return ctx.pass({ told: told.data.text });"#;
    cloud.world.workflow("human", &single("human", HUMAN));
    cloud.world.workflow("late", &single("late", late));
    let a = cloud.server("a").await;
    let reset = a.kernel.create_item("human", json!({ "title": "Reset" })).expect("reset");
    let login = a.kernel.create_item("late", json!({ "title": "Login" })).expect("login");
    soon(|| a.kernel.item(&login).ok().flatten().filter(|item| !item.timers.is_empty())).await;
    send(&a.kernel, &reset, login.as_str(), "cedo").expect("sent");
    let item = ended(&a.kernel, &login).await;
    assert_eq!(item.steps.last().expect("step").output["told"], "cedo");
}

async fn a_message_that_arrives_while_the_agent_works_is_read_before_its_step_ends(cloud: &Cloud) {
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.world.workflow("flow", &works("flow", ""));
    cloud.world.workflow("human", &single("human", HUMAN));
    let a = cloud.server("a").await;
    let reset = a.kernel.create_item("human", json!({ "title": "Reset" })).expect("reset");
    let login = a.kernel.create_item("flow", json!({ "title": "Login" })).expect("login");
    soon(|| (a.engine.runs() == 1).then_some(())).await;
    send(&a.kernel, &reset, "login", "mudei o contrato").expect("sent");
    a.engine.state.hold.store(false, Ordering::SeqCst);
    until(&a.kernel, &login, WorkItem::waiting_human).await;
    let requests = a.engine.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].prompt.text.contains("mudei o contrato"), "{}", requests[1].prompt.text);
    assert!(post(&a.kernel).to_wake().is_empty(), "it was read");
}

async fn a_task_that_ended_refuses_and_the_unread_message_goes_back(cloud: &Cloud) {
    cloud.world.workflow("human", &single("human", HUMAN));
    let a = cloud.server("a").await;
    let login = a.kernel.create_item("human", json!({ "title": "Login" })).expect("login");
    let reset = a.kernel.create_item("human", json!({ "title": "Reset" })).expect("reset");
    until(&a.kernel, &reset, WorkItem::waiting_human).await;
    send(&a.kernel, &login, "reset", "ainda aí?").expect("sent");
    a.kernel.human_input(&reset, "only", "approve", json!({})).expect("answer");
    ended(&a.kernel, &reset).await;
    let refused = send(&a.kernel, &login, reset.as_str(), "oi").expect_err("ended");
    assert!(refused.contains("already ended"), "{refused}");
    post(&a.kernel).to_wake();
    let back = post(&a.kernel).taken(login.as_str(), "h");
    assert_eq!(texts(&back), ["The task ended without reading your message."]);
    assert!(post(&a.kernel).taken(reset.as_str(), "h").is_empty());
    let twice = a.kernel.create_item("human", json!({ "title": "Login" })).expect("twin");
    let other = a.kernel.create_item("human", json!({ "title": "Other" })).expect("other");
    let unclear = send(&a.kernel, &other, "login", "oi").expect_err("two");
    assert!(unclear.contains(login.as_str()) && unclear.contains(twice.as_str()), "{unclear}");
}

async fn a_workflow_declares_who_it_talks_to_and_whether_it_wakes(cloud: &Cloud) {
    let related = r#"messages: { wake: false, from: ["flow"], exchange: 1, related: ["application.id"] },"#;
    cloud.world.workflow("flow", &works("flow", related));
    cloud.world.workflow("human", &single("human", HUMAN));
    let a = cloud.server("a").await;
    let shop = json!({ "id": "shop", "name": "Shop" });
    let reset = a.kernel.create_item("flow", json!({ "title": "Reset", "application": shop })).expect("reset");
    until(&a.kernel, &reset, WorkItem::waiting_human).await;
    let login = a.kernel.create_item("flow", json!({ "title": "Login", "application": shop })).expect("login");
    until(&a.kernel, &login, WorkItem::waiting_human).await;
    let requests = a.engine.requests();
    let told = requests.last().and_then(|request| request.session.append_system.clone()).unwrap_or_default();
    assert!(told.contains(&format!("(id {reset}")), "{told}");
    let far = a.kernel.create_item("human", json!({ "title": "Far" })).expect("far");
    assert!(send(&a.kernel, &far, "reset", "oi").is_err(), "only its own workflow writes to it");
    send(&a.kernel, &login, "reset", "oi").expect("sent");
    let over = send(&a.kernel, &login, "reset", "de novo").expect_err("limit");
    assert!(over.contains("already exchanged 1"), "{over}");
    assert!(post(&a.kernel).to_wake().is_empty(), "it does not wake");
    assert_eq!(texts(&post(&a.kernel).taken(reset.as_str(), "h")), ["oi"], "but it is there when it works again");
}
