use std::io::Read;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::header::HeaderMap;
use hyper::Request;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use tokio::net::TcpListener;

use dtnext_core::Clock;
use dtnext_net::{AuthMode, ServerState};
use dtnext_shard::{PlayerSeed, ShardOptions};

type HttpClient = Client<hyper_util::client::legacy::connect::HttpConnector, Full<Bytes>>;

async fn start() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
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
    let clock = Clock::new(Some(1_700_000_000));
    let handle = tokio::spawn(async move {
        let _ = dtnext_net::server::serve(listener, clock, state).await;
    });
    (format!("http://{addr}"), handle)
}

async fn post_raw(
    client: &HttpClient,
    url: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> (u16, HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method("POST").uri(url);
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let req = builder
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap();
    let resp = client.request(req).await.unwrap();
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

async fn post_json(
    client: &HttpClient,
    url: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> (u16, serde_json::Value) {
    let (status, _headers, bytes) = post_raw(client, url, body, headers).await;
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

fn gunzip(bytes: &[u8]) -> Vec<u8> {
    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).unwrap();
    out
}

#[tokio::test]
async fn account_flow_login_sync_and_gzip() {
    let (base, _h) = start().await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let auth = [("uid", "1"), ("secret", "1"), ("seqnum", "1")];

    // login
    let (status, login) = post_json(
        &client,
        &format!("{base}/account/login"),
        r#"{"token":"dev-token","clientVersion":"2.7.91"}"#,
        &[],
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(login["result"], 0);
    assert_eq!(login["uid"], "1");
    assert_eq!(login["secret"], "1");
    assert_eq!(login["serviceLicenseVersion"], 0);
    assert_eq!(login["majorVersion"], "446");

    // empty token -> result 3, no credentials
    let (status, login_fail) =
        post_json(&client, &format!("{base}/account/login"), r#"{"token":""}"#, &[]).await;
    assert_eq!(status, 200);
    assert_eq!(login_fail["result"], 3);
    assert!(login_fail.get("uid").is_none());
    assert!(login_fail.get("secret").is_none());

    // unauthorized sync
    let (status, unauthorized) =
        post_json(&client, &format!("{base}/account/syncData"), r#"{"platform":2}"#, &[]).await;
    assert_eq!(status, 401);
    assert_eq!(unauthorized["status"], 401);

    // identity syncData
    let (status, headers, identity) = post_raw(
        &client,
        &format!("{base}/account/syncData"),
        r#"{"platform":2}"#,
        &auth,
    )
    .await;
    assert_eq!(status, 200);
    assert!(headers.get("content-encoding").is_none());
    let sync: serde_json::Value = serde_json::from_slice(&identity).unwrap();
    assert_eq!(sync["result"], 0);
    assert_eq!(sync["ts"], 1_700_000_000i64);
    assert_eq!(sync["user"]["status"]["nickName"], "Doctor");
    assert_eq!(sync["user"]["pushFlags"]["status"], 1_700_000_000i64);
    assert!(sync["playerDataDelta"]["modified"].is_object());
    assert!(sync["playerDataDelta"]["deleted"].is_object());

    // gzip syncData (client sniffs magic); decompressed bytes must equal identity bytes
    let mut gzip_headers = auth.to_vec();
    gzip_headers.push(("accept-encoding", "gzip"));
    let (status, headers, gzipped) = post_raw(
        &client,
        &format!("{base}/account/syncData"),
        r#"{"platform":2}"#,
        &gzip_headers,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(headers.get("content-encoding").unwrap(), "gzip");
    assert!(gzipped.len() < identity.len());
    let decompressed = gunzip(&gzipped);
    assert_eq!(decompressed, identity);

    // identity again: cache hit, same bytes
    let (status, _headers, identity2) = post_raw(
        &client,
        &format!("{base}/account/syncData"),
        r#"{"platform":2}"#,
        &auth,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(identity2, identity);

    // syncStatus
    let (status, sync_status) =
        post_json(&client, &format!("{base}/account/syncStatus"), r#"{}"#, &auth).await;
    assert_eq!(status, 200);
    assert_eq!(sync_status["ts"], 1_700_000_000i64);
    assert!(sync_status["result"].is_object());
    assert!(sync_status["playerDataDelta"]["modified"].is_object());

    // syncPushMessage
    let (status, push) = post_json(
        &client,
        &format!("{base}/account/syncPushMessage"),
        r#"{}"#,
        &auth,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(push["now"], 1_700_000_000i64);
    assert_eq!(push["next"], 1_700_000_060i64);
    assert!(push["playerDataDelta"]["deleted"].is_object());

    // syncStatus without auth -> 401
    let (status, unauthorized) =
        post_json(&client, &format!("{base}/account/syncStatus"), r#"{}"#, &[]).await;
    assert_eq!(status, 401);
    assert_eq!(unauthorized["status"], 401);
}