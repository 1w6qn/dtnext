//! /building/buyLabor 的 HTTP 层：dev 鉴权、路径 delta（无 ts、不 gzip）、畸形 body 400、缺 secret 401。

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

/// 真实存档 labor 已满 225；调到 100 才能观察到 +20 增量。
fn seed() -> PlayerSeed {
    match std::fs::read(REAL_SAVE) {
        Ok(bytes) => {
            let mut value: serde_json::Value = serde_json::from_slice(&bytes).expect("parse save");
            value["building"]["status"]["labor"]["value"] = serde_json::json!(100);
            PlayerSeed::Json(Arc::new(serde_json::to_vec(&value).expect("serialize save")))
        }
        Err(err) => {
            eprintln!("skip real save ({err}); using minimal seed");
            PlayerSeed::Minimal
        }
    }
}

async fn start(
    seed: PlayerSeed,
    package: Option<Arc<dtnext_data::Package>>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let options = ShardOptions {
        package,
        snapshot_interval_ms: 0,
        ..ShardOptions::default()
    };
    let router = dtnext_shard::ShardRouter::spawn(1, seed, options).unwrap();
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

const AUTHED: [(&str, &str); 3] = [
    ("uid", "alice"),
    ("secret", "dev-secret"),
    ("seqnum", "1"),
];

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("json body")
}

async fn sync_data(client: &HttpClient, base: &str) -> serde_json::Value {
    let (status, _, body) = post_raw(
        client,
        &format!("{base}/account/syncData"),
        r#"{"platform":"android","network":{"...":null}}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    json(&body)
}

#[tokio::test]
async fn buy_labor_returns_delta_and_no_gzip() {
    if !std::path::Path::new(REAL_SAVE).is_file() || package().is_none() {
        eprintln!("skip: save or package missing");
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/buyLabor"),
        r#"{"costAp":10}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(headers.get("content-encoding").is_none());
    let body = json(&body);
    assert!(body.get("ts").is_none(), "delta 响应不带 ts: {body}");
    assert_eq!(
        body.pointer("/playerDataDelta/modified/status/ap"),
        Some(&serde_json::json!(843))
    );
    assert_eq!(
        body.pointer("/playerDataDelta/modified/building/status/labor/value"),
        Some(&serde_json::json!(120))
    );
    let state = sync_data(&client, &base).await;
    assert_eq!(state.pointer("/user/status/ap"), Some(&serde_json::json!(843)));
    assert_eq!(
        state.pointer("/user/building/status/labor/value"),
        Some(&serde_json::json!(120))
    );
}

#[tokio::test]
async fn empty_body_is_a_no_op() {
    if !std::path::Path::new(REAL_SAVE).is_file() || package().is_none() {
        eprintln!("skip: save or package missing");
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/buyLabor"),
        "{}",
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        json(&body).pointer("/playerDataDelta/modified"),
        Some(&serde_json::json!({}))
    );
    let state = sync_data(&client, &base).await;
    assert_eq!(state.pointer("/user/status/ap"), Some(&serde_json::json!(853)));
    assert_eq!(
        state.pointer("/user/building/status/labor/value"),
        Some(&serde_json::json!(100))
    );
}

#[tokio::test]
async fn malformed_body_is_bad_request() {
    if !std::path::Path::new(REAL_SAVE).is_file() || package().is_none() {
        eprintln!("skip: save or package missing");
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for body in [r#"{"costAp":"x"}"#, r#"{"buyCount":1.5}"#, "[]", "not json"] {
        let (status, _, raw) = post_raw(
            &client,
            &format!("{base}/building/buyLabor"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(json(&raw)["code"], serde_json::json!("BAD_REQUEST"), "{body}");
    }
}

#[tokio::test]
async fn buy_labor_requires_auth() {
    if !std::path::Path::new(REAL_SAVE).is_file() || package().is_none() {
        eprintln!("skip: save or package missing");
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, raw) = post_raw(
        &client,
        &format!("{base}/building/buyLabor"),
        r#"{"costAp":10}"#,
        &[],
    )
    .await;
    assert_eq!(status, 401);
    assert_eq!(json(&raw)["status"], serde_json::json!(401));
}
