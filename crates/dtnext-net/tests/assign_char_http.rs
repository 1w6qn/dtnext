//! /building/assignChar 的 HTTP 层行为：dev 鉴权、路径 delta、业务拒绝、400/401。
//!
//! 有真实存档时断言房间槽位变化；内容包缺失时上限校验退化为不校验（仍测协议形状）。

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

#[tokio::test]
async fn assign_returns_path_delta_and_no_gzip() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/assignChar"),
        r#"{"roomSlotId":"slot_3","charInstIdList":[11,-1,-1,-1,-1]}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        headers.get("content-encoding").is_none(),
        "interaction 小响应固定 identity，不做 gzip"
    );
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let slots = &json["playerDataDelta"]["modified"]["building"]["roomSlots"];
    assert_eq!(
        slots["slot_3"]["charInstIds"],
        serde_json::json!([11, -1, -1, -1, -1])
    );
    assert_eq!(slots["slot_15"]["charInstIds"], serde_json::json!([141, -1, 22]));
    assert_eq!(json["playerDataDelta"]["deleted"], serde_json::json!({}));

    // 下一次全量同步能看到派驻结果（缓存按 version 失效）。
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/account/syncData"),
        "{}",
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    let synced: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_3"]["charInstIds"],
        serde_json::json!([11, -1, -1, -1, -1])
    );
}

#[tokio::test]
async fn over_capacity_returns_empty_delta() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let pkg = package();
    if pkg.is_none() {
        eprintln!("skip: no package, capacity check disabled");
        return;
    }
    let (base, _h) = start(pkg).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/assignChar"),
        r#"{"roomSlotId":"slot_25","charInstIdList":[11,22,33,44]}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200, "业务拒绝仍是 HTTP 200");
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["playerDataDelta"]["modified"], serde_json::json!({}));

    // 拒绝后目标房间保持原状。
    let (_, _, body) = post_raw(&client, &format!("{base}/account/syncData"), "{}", &AUTHED).await;
    let synced: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_25"]["charInstIds"],
        serde_json::json!([249, 198, 295])
    );
}

#[tokio::test]
async fn malformed_body_is_bad_request() {
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    for body in [
        r#"{}"#,
        r#"{"roomSlotId":"slot_3"}"#,
        r#"{"roomSlotId":"slot_3","charInstIdList":"not-an-array"}"#,
        r#"{"roomSlotId":"slot_3","charInstIdList":["x"]}"#,
        r#"not json"#,
    ] {
        let (status, _, bytes) = post_raw(
            &client,
            &format!("{base}/building/assignChar"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 400, "body={body}");
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["status"], 1);
        assert_eq!(json["code"], "BAD_REQUEST");
    }
}

#[tokio::test]
async fn assign_requires_auth_and_unknown_slot_is_noop() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let body = r#"{"roomSlotId":"slot_3","charInstIdList":[11,-1,-1,-1,-1]}"#;

    // 无 secret → 401
    let (status, _, _) = post_raw(
        &client,
        &format!("{base}/building/assignChar"),
        body,
        &[("uid", "alice"), ("seqnum", "1")],
    )
    .await;
    assert_eq!(status, 401);

    // 未知槽位 → 200 空 delta（参考实现静默 no-op）
    let (status, _, bytes) = post_raw(
        &client,
        &format!("{base}/building/assignChar"),
        r#"{"roomSlotId":"slot_99","charInstIdList":[11,-1,-1,-1,-1]}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["playerDataDelta"]["modified"], serde_json::json!({}));
}
