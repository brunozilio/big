mod support;

use axum::http::{Method, StatusCode};
use support::World;

#[tokio::test(flavor = "multi_thread")]
async fn a_lease_callback_for_a_token_no_agent_holds_is_not_found() {
    let world = World::new().await;
    let path = format!("{}nope", orchestrator::LEASE_CALLBACK_PATH);
    let (status, body) = world.send(Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "not_found");
}
