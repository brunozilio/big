#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

mod support;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::BodyExt;
use objects::testing::Place;
use serde_json::{Value, json};
use support::{Extra, World};
use tower::ServiceExt;

async fn server(place: &Place) -> World {
    World::equipped(Extra { storage: Some(place.clone()), ..Extra::default() }).await
}

async fn asked(world: &World, request: Request<Body>) -> (StatusCode, HeaderMap, Bytes) {
    let response = world.router.clone().oneshot(request).await.expect("response");
    let (status, headers) = (response.status(), response.headers().clone());
    (status, headers, response.into_body().collect().await.expect("body").to_bytes())
}

async fn upload(world: &World, name: &str, text: &str) -> Value {
    let body = format!(
        "--f\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\r\n{text}\r\n--f--\r\n"
    );
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/attachments")
        .header("content-type", "multipart/form-data; boundary=f")
        .body(Body::from(body))
        .expect("request");
    let (status, _, bytes) = asked(world, request).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_slice(&bytes).expect("json")
}

async fn read(world: &World, path: &str, range: Option<&str>) -> (StatusCode, HeaderMap, Bytes) {
    let mut request = Request::builder().uri(path).header("host", "127.0.0.1:7999");
    if let Some(range) = range {
        request = request.header("range", range);
    }
    asked(world, request.body(Body::empty()).expect("request")).await
}

fn header(headers: &HeaderMap, name: &str) -> String {
    headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_uploaded_on_one_server_is_read_whole_and_in_part_on_another() {
    let place = Place::start();
    let (one, two) = (server(&place).await, server(&place).await);
    let text = "0123456789".repeat(50_000);
    let kept = upload(&one, "meu vídeo.mp4", &text).await;
    assert_eq!((kept["name"].as_str(), kept["size"].as_u64()), (Some("meu vídeo.mp4"), Some(500_000)));
    let path = format!("/api/attachments/{}", kept["id"].as_str().expect("id"));

    let (status, headers, bytes) = read(&two, &path, None).await;
    assert_eq!((status, bytes.len()), (StatusCode::OK, 500_000));
    assert_eq!(header(&headers, "content-type"), "video/mp4");
    assert_eq!((header(&headers, "accept-ranges"), header(&headers, "content-length")), ("bytes".into(), "500000".into()));
    let (status, headers, bytes) = read(&two, &path, Some("bytes=10-24")).await;
    assert_eq!((status, &bytes[..]), (StatusCode::PARTIAL_CONTENT, b"012345678901234".as_slice()));
    assert_eq!(header(&headers, "content-range"), "bytes 10-24/500000");
    let (status, headers, _) = read(&two, &path, Some("bytes=500000-")).await;
    assert_eq!((status, header(&headers, "content-range")), (StatusCode::RANGE_NOT_SATISFIABLE, "bytes */500000".into()));
    for missing in ["/api/attachments/abcdef", "/api/attachments/..%2Fx"] {
        assert_eq!(read(&two, missing, None).await.0, StatusCode::NOT_FOUND, "{missing}");
    }

    let packed = Request::builder().uri(&path).header("host", "127.0.0.1:7999").header("accept-encoding", "gzip");
    let (status, headers, bytes) = asked(&two, packed.body(Body::empty()).expect("request")).await;
    assert_eq!((status, header(&headers, "content-encoding")), (StatusCode::OK, "gzip".into()));
    assert!(bytes.ends_with(&500_000_u32.to_le_bytes()), "the packed file is whole");

    let local = two.dir.path().join("data/attachments");
    assert!(!local.exists(), "nothing durable stays on the server's disk");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_names_its_attachment_by_reference_and_a_storage_that_fails_stops_the_request() {
    let place = Place::start();
    let (one, two) = (server(&place).await, server(&place).await);
    let kept = upload(&one, "nota 1.txt", "oi").await;
    let body = json!({ "text": "com anexo", "issue": null, "model": "auto", "attachments": [kept["id"]] });
    let (status, item) = two.send(Method::POST, "/api/items", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{item}");
    let id = domain::workflow::ItemId::from(item["id"].as_str().expect("id"));
    let input = two.handle.item(&id).expect("item").expect("kept").input;
    let wanted = format!("object://attachments/{}/nota%201.txt", kept["id"].as_str().expect("id"));
    assert_eq!(input["attachments"], json!([wanted]));

    place.refuse(&[500; 8]);
    let (status, _) = two.send(Method::POST, "/api/items", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "the attachment is not silently left out");
    place.refuse(&[]);
    let path = format!("/api/attachments/{}", kept["id"].as_str().expect("id"));
    place.refuse(&[500; 8]);
    assert_eq!(read(&two, &path, None).await.0, StatusCode::BAD_GATEWAY);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_over_the_limit_of_the_server_says_the_limit() {
    let world = World::new().await;
    let most = server::most_body() + 1024;
    let filling = "x".repeat(most);
    let form = format!("--f\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\n{filling}\r\n--f--\r\n");
    let sent = [
        ("/api/attachments", "multipart/form-data; boundary=f", form),
        ("/api/items", "application/json", json!({ "text": filling }).to_string()),
    ];
    for (path, kind, body) in sent {
        let request = Request::builder().method(Method::POST).uri(path).header("content-type", kind);
        let (status, _, bytes) = asked(&world, request.body(Body::from(body)).expect("request")).await;
        let told: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{path}: {told}");
        assert_eq!(told["error"]["code"], "too_large", "{path}");
        let limit = format!("{} MB", server::most_body() >> 20);
        assert!(told["error"]["message"].as_str().is_some_and(|text| text.contains(&limit)), "{path}: {told}");
    }
}
