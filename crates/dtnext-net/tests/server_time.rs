use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::Request;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use tokio::net::TcpListener;

use std::sync::Arc;

use dtnext_core::Clock;
use dtnext_net::{AuthMode, ServerState};
use dtnext_shard::{PlayerSeed, ShardOptions};

async fn start() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let clock = Clock::new(Some(1_700_000_000));
    let router = dtnext_shard::ShardRouter::spawn(
        1,
        PlayerSeed::Minimal,
        ShardOptions::default(),
    )
    .unwrap();
    let state = Arc::new(ServerState::new(
        "1".to_string(),
        "1".to_string(),
        "446".to_string(),
        AuthMode::Single,
        router,
    ));
    let handle = tokio::spawn(async move {
        let _ = dtnext_net::server::serve(listener, clock, state).await;
    });
    (format!("http://{addr}"), handle)
}

async fn get(client: &Client<hyper_util::client::legacy::connect::HttpConnector, Empty<Bytes>>, url: &str) -> (u16, Vec<u8>, Option<String>) {
    let req = Request::builder()
        .method("GET")
        .uri(url)
        .body(Empty::new())
        .unwrap();
    let resp = client.request(req).await.unwrap();
    let status = resp.status().as_u16();
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let body = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, body, ctype)
}

#[tokio::test]
async fn server_time_matches_legacy_bytes() {
    let (base, _h) = start().await;
    let client: Client<_, Empty<Bytes>> = Client::builder(TokioExecutor::new()).build_http();

    let (status, body, ctype) = get(&client, &format!("{base}/general/v1/server_time")).await;
    assert_eq!(status, 200);
    assert_eq!(ctype.as_deref(), Some("application/json; charset=utf-8"));
    assert_eq!(
        String::from_utf8(body).unwrap(),
        "{\"status\":0,\"msg\":\"OK\",\"data\":{\"serverTime\":1700000000,\"isHoliday\":false}}"
    );

    let (status, body, _) = get(&client, &format!("{base}/auth/general/v1/server_time")).await;
    assert_eq!(status, 200);
    assert_eq!(
        String::from_utf8(body).unwrap(),
        "{\"status\":0,\"type\":\"A\",\"msg\":\"OK\",\"data\":{\"serverTime\":1700000000,\"isHoliday\":false}}"
    );
}

#[tokio::test]
async fn post_to_get_route_returns_html_404() {
    let (base, _h) = start().await;
    let client: Client<_, Empty<Bytes>> = Client::builder(TokioExecutor::new()).build_http();
    let req = Request::builder()
        .method("POST")
        .uri(format!("{base}/general/v1/server_time"))
        .body(Empty::new())
        .unwrap();
    let resp = client.request(req).await.unwrap();
    assert_eq!(resp.status().as_u16(), 404);
    let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
    assert!(ctype.starts_with("text/html"));
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("Cannot POST /general/v1/server_time"), "body: {text}");
}