//! /building/batchChangeWorkChar 的 HTTP 层行为：202、delta、空体自动换班、400/401。
//!
//! 真实存档缺失时用 minimal seed 仍能测协议形状（delta 为空）。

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

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;
const SECRET: &str = "dev-secret";

type HttpClient = Client<hyper_util::client::legacy::connect::HttpConnector, Full<Bytes>>;

fn seed() -> PlayerSeed {
    match std::fs::read(REAL_SAVE) {
        Ok(bytes) => PlayerSeed::Json(Arc::new(bytes)),
        Err(err) => {
            eprintln!("skip real save ({err}); using minimal seed");
            PlayerSeed::Minimal
        }
    }
}

fn package() -> Option<Arc<dtnext_data::Package>> {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/pkg")
        .join(PKG_HASH);
    if !dir.join("manifest.json").is_file() {
        eprintln!("skip: package not found {}", dir.display());
        return None;
    }
    Some(Arc::new(dtnext_data::Package::open(dir).expect("open package")))
}

async fn start(package: Option<Arc<dtnext_data::Package>>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let options = ShardOptions {
        package,
        snapshot_interval_ms: 0,
        ..ShardOptions::default()
    };
    let router = dtnext_shard::ShardRouter::spawn(1, seed(), options).unwrap();
    let state = Arc::new(ServerState::new(
        "1".to_string(),
        SECRET.to_string(),
        "446".to_string(),
        AuthMode::Dev,
        router,
    ));
    let clock = Clock::new(Some(TS));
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

const AUTHED: [(&str, &str); 4] = [
    ("uid", "alice"),
    ("secret", "dev-secret"),
    ("seqnum", "1"),
    ("Accept-Encoding", "gzip"),
];

/// syncData 不带 Accept-Encoding（gzip 由 account_flow 覆盖），这里直接解析 identity JSON。
async fn sync_data(client: &HttpClient, base: &str) -> serde_json::Value {
    let plain: [(&str, &str); 3] = [
        ("uid", "alice"),
        ("secret", "dev-secret"),
        ("seqnum", "1"),
    ];
    let (status, _, body) = post_raw(client, &format!("{base}/account/syncData"), "{}", &plain).await;
    assert_eq!(status, 200);
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn empty_body_returns_202_and_delta() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/batchChangeWorkChar"),
        "{}",
        &AUTHED,
    )
    .await;
    assert_eq!(status, 202, "参考实现返回 202 Accepted");
    assert!(
        headers.get("content-encoding").is_none(),
        "interaction 小响应固定 identity，不做 gzip"
    );
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let slots = &json["playerDataDelta"]["modified"]["building"]["roomSlots"];
    assert!(
        slots.is_object(),
        "空体全局换班应带来 roomSlots delta: {json}"
    );
    // 真实存档 slot_23 HIRE 换成满心情的 [79]。
    assert_eq!(slots["slot_23"]["charInstIds"], serde_json::json!([79]));
    let sync = sync_data(&client, &base).await;
    assert_eq!(
        sync["user"]["building"]["roomSlots"]["slot_23"]["charInstIds"],
        serde_json::json!([79])
    );
}

#[tokio::test]
async fn explicit_batch_returns_path_delta() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/batchChangeWorkChar"),
        r#"{"roomSlotId":"slot_3","charInstIdList":[11,-1,-1,-1,-1]}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 202);
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let slots = &json["playerDataDelta"]["modified"]["building"]["roomSlots"];
    assert_eq!(slots["slot_3"]["charInstIds"], serde_json::json!([11, -1, -1, -1, -1]));
    assert_eq!(slots["slot_15"]["charInstIds"], serde_json::json!([141, -1, 22]));
}

#[tokio::test]
async fn malformed_body_is_bad_request() {
    let (base, _h) = start(None).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for body in [
        "[]",
        "1",
        r#"{"roomSlotId":5}"#,
        r#"{"charInstIdList":"x"}"#,
        r#"{"charInstIdList":[1,"x"]}"#,
        "not json",
    ] {
        let (status, _, bytes) = post_raw(
            &client,
            &format!("{base}/building/batchChangeWorkChar"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 400, "body {body} should be 400");
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["code"], "BAD_REQUEST");
        assert_eq!(json["status"], 1.0);
    }
}

#[tokio::test]
async fn batch_requires_auth() {
    let (base, _h) = start(None).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let no_auth: [(&str, &str); 0] = [];
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/batchChangeWorkChar"),
        "{}",
        &no_auth,
    )
    .await;
    assert_eq!(status, 401);
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], 401.0);
}
