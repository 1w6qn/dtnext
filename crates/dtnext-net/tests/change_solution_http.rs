//! /building/changeManufactureSolution 的 HTTP 层行为：200 + change/playerDataDelta、400、401、no-op。
//!
//! 内容包缺失时只测协议形状（配方表为空 ⇒ 切换被拒，delta 为空）。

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

const AUTHED: [(&str, &str); 3] = [
    ("uid", "alice"),
    ("secret", "dev-secret"),
    ("seqnum", "1"),
];

async fn sync_data(client: &HttpClient, base: &str) -> serde_json::Value {
    let (status, _, body) = post_raw(client, &format!("{base}/account/syncData"), "{}", &AUTHED).await;
    assert_eq!(status, 200);
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn change_returns_200_with_change_and_delta() {
    if !std::path::Path::new(REAL_SAVE).is_file() || package().is_none() {
        eprintln!("skip: real save/package not found");
        return;
    }
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/changeManufactureSolution"),
        r#"{"roomSlotId":"slot_25","targetFormulaId":"1","solutionCount":40}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        headers.get("content-encoding").is_none(),
        "交互端点小响应固定 identity，不做 gzip"
    );
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["change"], serde_json::json!(false));
    let slot = &json["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"]["slot_25"];
    assert_eq!(slot["formulaId"], serde_json::json!("1"));
    assert_eq!(slot["remainSolutionCnt"], serde_json::json!(40));
    assert_eq!(json["playerDataDelta"]["deleted"], serde_json::json!({}));

    // 下一次全量同步能看到结算结果（旧配方 99 份产出已入包）与切换后的房间状态。
    let sync = sync_data(&client, &base).await;
    let user = &sync["user"];
    assert_eq!(user["inventory"]["3003"], serde_json::json!(2239));
    assert_eq!(
        user["building"]["rooms"]["MANUFACTURE"]["slot_25"]["formulaId"],
        serde_json::json!("1")
    );
}

#[tokio::test]
async fn noop_cases_return_empty_delta() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    for body in [
        r#"{"roomSlotId":"slot_99","targetFormulaId":"1","solutionCount":10}"#,
        r#"{"roomSlotId":"slot_25","targetFormulaId":"F_NO_SUCH","solutionCount":10}"#,
    ] {
        let (status, _, raw) = post_raw(
            &client,
            &format!("{base}/building/changeManufactureSolution"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 200);
        let json: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(json["change"], serde_json::json!(false));
        assert_eq!(
            json["playerDataDelta"]["modified"].as_object().map(|m| m.len()),
            Some(0),
            "no-op 必须返回空 delta: {json}"
        );
    }
}

#[tokio::test]
async fn malformed_body_is_bad_request() {
    let (base, _h) = start(None).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for body in [
        "{}",
        r#"{"roomSlotId":"slot_25"}"#,
        r#"{"roomSlotId":5,"targetFormulaId":"1","solutionCount":10}"#,
        r#"{"roomSlotId":"slot_25","targetFormulaId":"1","solutionCount":"x"}"#,
        "not json",
        "[]",
    ] {
        let (status, _, raw) = post_raw(
            &client,
            &format!("{base}/building/changeManufactureSolution"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 400, "body {body} 应被拒绝");
        let json: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(json["code"], serde_json::json!("BAD_REQUEST"));
    }
}

#[tokio::test]
async fn change_requires_auth() {
    let (base, _h) = start(None).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, _) = post_raw(
        &client,
        &format!("{base}/building/changeManufactureSolution"),
        r#"{"roomSlotId":"slot_25","targetFormulaId":"1","solutionCount":10}"#,
        &[("uid", "alice")],
    )
    .await;
    assert_eq!(status, 401);
}
