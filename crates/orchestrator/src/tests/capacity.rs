use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::json;

use super::servers::{AGENT, Cloud, HUMAN, Server, scenarios, single, soon};
use super::*;

scenarios!(
    a_full_server_leaves_the_rest_waiting_and_a_new_one_takes_it,
    what_waits_while_every_server_is_full_is_listed_goes_on_when_there_is_room_and_can_be_cancelled,
    the_server_with_less_to_do_takes_first,
    an_item_in_the_middle_of_its_steps_goes_on_where_it_is,
    an_item_that_only_waits_for_a_person_goes_on_when_every_server_is_full,
    what_a_server_that_leaves_was_doing_waits_until_another_has_room,
);

fn queued(server: &Server) -> usize {
    server.kernel.queued().expect("queue").len()
}

fn made(server: &Server, count: usize) -> Vec<ItemId> {
    (0..count).map(|_| server.kernel.create_item("agent", json!({ "title": "t" })).expect("item")).collect()
}

fn holding(cloud: &Cloud, capacity: usize) {
    cloud.capacity.store(capacity, Ordering::SeqCst);
    cloud.world.engine.state.hold.store(true, Ordering::SeqCst);
    cloud.world.engine.state.hold_resumed.store(true, Ordering::SeqCst);
    cloud.world.workflow("agent", &single("agent", AGENT));
}

fn released(servers: &[&Server]) {
    for server in servers {
        server.engine.state.hold.store(false, Ordering::SeqCst);
        server.engine.state.hold_resumed.store(false, Ordering::SeqCst);
    }
}

async fn a_full_server_leaves_the_rest_waiting_and_a_new_one_takes_it(cloud: &Cloud) {
    holding(cloud, 1);
    let a = cloud.server("a").await;
    let ids = made(&a, 2);
    soon(|| (a.engine.runs() == 1 && queued(&a) == 1).then_some(())).await;
    assert!(a.kernel.full());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!((a.engine.runs(), queued(&a)), (1, 1), "nothing more starts here");
    let b = cloud.server("b").await;
    soon(|| (b.engine.runs() == 1).then_some(())).await;
    soon(|| (queued(&a) == 0).then_some(())).await;
    released(&[&a, &b]);
    for id in &ids {
        assert!(ended(&a.kernel, id).await.is_finished());
    }
    assert_eq!((a.engine.runs(), b.engine.runs()), (1, 1));
    soon(|| (!a.kernel.full() && !b.kernel.full()).then_some(())).await;
}

async fn what_waits_while_every_server_is_full_is_listed_goes_on_when_there_is_room_and_can_be_cancelled(cloud: &Cloud) {
    holding(cloud, 1);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let ids = made(&a, 4);
    soon(|| (a.engine.runs() == 1 && b.engine.runs() == 1 && queued(&b) == 2).then_some(())).await;
    let waiting = b.kernel.queued().expect("queue");
    b.kernel.cancel(&waiting[1].item).expect("cancelled");
    assert_eq!(queued(&a), 1, "what ended waits no more");
    released(&[&a, &b]);
    for id in &ids {
        ended(&a.kernel, id).await;
    }
    assert!(a.kernel.item(&waiting[0].item).expect("read").expect("item").is_finished());
    assert_eq!(a.engine.runs() + b.engine.runs(), 3);
    assert_eq!(queued(&a), 0);
}

async fn the_server_with_less_to_do_takes_first(cloud: &Cloud) {
    holding(cloud, 4);
    let a = cloud.server("a").await;
    let ids = made(&a, 1);
    soon(|| (a.engine.runs() == 1).then_some(())).await;
    let (b, c) = (cloud.server("b").await, cloud.server("c").await);
    b.kernel.occupied_by(Arc::new(|| 2));
    tokio::time::sleep(Duration::from_secs(1)).await;
    a.kernel.adopt_no_more();
    a.kernel.stopped().await;
    soon(|| (c.engine.runs() == 1).then_some(())).await;
    assert_eq!(b.engine.runs(), 0);
    released(&[&b, &c]);
    ended(&c.kernel, &ids[0]).await;
}

async fn an_item_that_only_waits_for_a_person_goes_on_when_every_server_is_full(cloud: &Cloud) {
    holding(cloud, 1);
    cloud.world.workflow("human", &single("human", HUMAN));
    let a = cloud.server("a").await;
    let id = a.kernel.create_item("human", json!({ "title": "t" })).expect("item");
    until(&a.kernel, &id, WorkItem::waiting_human).await;
    let busy = made(&a, 1);
    soon(|| a.kernel.full().then_some(())).await;
    a.kernel.human_input(&id, "only", "approve", json!({})).expect("answer");
    assert!(ended(&a.kernel, &id).await.is_finished());
    released(&[&a]);
    ended(&a.kernel, &busy[0]).await;
}

async fn what_a_server_that_leaves_was_doing_waits_until_another_has_room(cloud: &Cloud) {
    holding(cloud, 1);
    let (a, b) = (cloud.server("a").await, cloud.server("b").await);
    let ids = made(&a, 1);
    soon(|| (a.engine.runs() == 1).then_some(())).await;
    let other = made(&b, 1);
    soon(|| (b.engine.runs() == 1).then_some(())).await;
    a.kernel.adopt_no_more();
    a.kernel.stopped().await;
    soon(|| (queued(&b) == 1).then_some(())).await;
    assert_eq!(b.kernel.servers().expect("servers"), 1, "one that leaves counts no more");
    released(&[&b]);
    for id in ids.iter().chain(&other) {
        assert!(ended(&b.kernel, id).await.is_finished());
    }
    assert_eq!(queued(&b), 0);
}

async fn an_item_in_the_middle_of_its_steps_goes_on_where_it_is(cloud: &Cloud) {
    cloud.capacity.store(1, Ordering::SeqCst);
    let body = "for (let n = 0; n < 4; n += 1) await ctx.exec(\"sleep 0.6\"); return ctx.pass({});";
    cloud.world.workflow("steps", &single("steps", body));
    let a = cloud.server("a").await;
    let first = a.kernel.create_item("steps", json!({ "title": "t" })).expect("item");
    soon(|| a.kernel.full().then_some(())).await;
    a.kernel.occupied_by(Arc::new(|| 1));
    let second = a.kernel.create_item("steps", json!({ "title": "t" })).expect("item");
    assert!(ended(&a.kernel, &first).await.is_finished());
    let waiting = a.kernel.queued().expect("queue");
    assert!(waiting.len() == 1 && waiting[0].item == second, "{waiting:?}");
    let b = cloud.server("b").await;
    assert!(ended(&b.kernel, &second).await.is_finished());
}
