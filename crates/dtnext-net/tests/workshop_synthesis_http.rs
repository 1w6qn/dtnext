//! /building/workshopSynthesis 的 HTTP 层：dev 鉴权、results + 路径 delta（无 ts、不 gzip）、
//! 材料不足时 results 为 null、畸形 body 400、缺 secret 401。
//!
//! 真实存档 rooms.WORKSHOP.slot_32 是空槽；formula 1 = 碳 3112 x2 → 3131 x1，手续费 800，
//! 心情 360000。224 = char_003_kalts（无成本类技能）。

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
use serde_json::json;

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;
const SECRET: &str = "dev-secret";
const KALTS: i64 = 224;
const AP_FULL: i64 = 8_640_000;
const CARBON: &str = "3112";
const BRICK: &str = "3131";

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

/// 真实存档 + 指定碳/金币/加工站干员。
fn seed() -> Option<PlayerSeed> {
    let raw = match std::fs::read(REAL_SAVE) {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!("skip: real save not readable ({err})");
            return None;
        }
    };
    let mut save: serde_json::Value = serde_json::from_slice(&raw).expect("parse real save");
    save["inventory"][CARBON] = json!(10);
    save["inventory"][BRICK] = json!(0);
    save["status"]["gold"] = json!(10_000);
    save["building"]["roomSlots"]["slot_32"]["charInstIds"] = json!([KALTS]);
    save["building"]["chars"][KALTS.to_string()]["ap"] = json!(AP_FULL);
    Some(PlayerSeed::Json(Arc::new(
        serde_json::to_vec(&save).expect("serialize seed"),
    )))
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
async fn synthesis_returns_results_and_path_delta() {
    let Some(pkg) = package() else { return };
    let Some(seed) = seed() else { return };
    let (base, _handle) = start(seed, Some(pkg)).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/workshopSynthesis"),
        r#"{"formulaId":"1","times":3}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(!headers.contains_key("content-encoding"), "identity 响应");
    let body = json(&body);
    assert_eq!(body["results"], json!({"type": 3, "id": BRICK, "count": 3}));
    assert!(body.get("ts").is_none(), "合成响应不带 ts");
    let modified = &body["playerDataDelta"]["modified"];
    assert_eq!(modified["inventory"][CARBON], json!(4));
    assert_eq!(modified["inventory"][BRICK], json!(3));
    assert_eq!(modified["status"]["gold"], json!(10_000 - 2_400));
    assert_eq!(
        modified["building"]["chars"][KALTS.to_string()]["ap"],
        json!(AP_FULL - 3 * 360_000)
    );
    let synced = sync_data(&client, &base).await;
    assert_eq!(synced["user"]["inventory"][CARBON], json!(4));
    assert_eq!(synced["user"]["inventory"][BRICK], json!(3));
}

#[tokio::test]
async fn times_are_clamped_to_affordable_units() {
    let Some(pkg) = package() else { return };
    let Some(seed) = seed() else { return };
    let (base, _handle) = start(seed, Some(pkg)).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/workshopSynthesis"),
        r#"{"formulaId":"1","times":9}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    let body = json(&body);
    assert_eq!(
        body["results"],
        json!({"type": 3, "id": BRICK, "count": 5}),
        "10 个碳只够 5 次"
    );
    // 一条未解锁配方 → no-op（results 为 null、空 delta）。
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/workshopSynthesis"),
        r#"{"formulaId":"68","times":1}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    let body = json(&body);
    assert_eq!(body["results"], serde_json::Value::Null);
    assert_eq!(body["playerDataDelta"]["modified"], json!({}));
}

#[tokio::test]
async fn malformed_body_is_bad_request() {
    let Some(pkg) = package() else { return };
    let Some(seed) = seed() else { return };
    let (base, _handle) = start(seed, Some(pkg)).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for body in [
        "{}",
        r#"{"formulaId":"1"}"#,
        r#"{"times":1}"#,
        r#"{"formulaId":1,"times":1}"#,
        r#"{"formulaId":"1","times":"x"}"#,
        "not json",
    ] {
        let (status, _, bytes) = post_raw(
            &client,
            &format!("{base}/building/workshopSynthesis"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 400, "body {body}");
        let value = json(&bytes);
        assert_eq!(value["code"], json!("BAD_REQUEST"));
        assert_eq!(value["status"], json!(1));
    }
}

#[tokio::test]
async fn synthesis_requires_auth() {
    let Some(pkg) = package() else { return };
    let Some(seed) = seed() else { return };
    let (base, _handle) = start(seed, Some(pkg)).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, _) = post_raw(
        &client,
        &format!("{base}/building/workshopSynthesis"),
        r#"{"formulaId":"1","times":1}"#,
        &[("uid", "alice"), ("seqnum", "1")],
    )
    .await;
    assert_eq!(status, 401);
}
