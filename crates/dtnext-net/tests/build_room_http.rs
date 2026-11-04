//! /building/buildRoom 的 HTTP 层：dev 鉴权、路径 delta、业务拒绝（成本/电力）、400/401。
//!
//! 真实存档是满配布局：不补材料时建造被成本校验拒绝；补材料后「同槽位重建同类型房间」
//! 电力不变，可以建造成功。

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
const CARBON: &str = "3131";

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

fn seed() -> PlayerSeed {
    match std::fs::read(REAL_SAVE) {
        Ok(bytes) => PlayerSeed::Json(Arc::new(bytes)),
        Err(err) => {
            eprintln!("skip real save ({err}); using minimal seed");
            PlayerSeed::Minimal
        }
    }
}

/// 真实存档 + 补建造材料（碳）。
fn seed_with_carbon(count: i64) -> PlayerSeed {
    let Ok(bytes) = std::fs::read(REAL_SAVE) else {
        return PlayerSeed::Minimal;
    };
    let mut save: serde_json::Value = serde_json::from_slice(&bytes).expect("parse save");
    if let Some(inventory) = save.get_mut("inventory").and_then(|v| v.as_object_mut()) {
        inventory.insert(CARBON.to_string(), serde_json::json!(count));
    }
    PlayerSeed::Json(Arc::new(serde_json::to_vec(&save).expect("encode save")))
}

async fn start(seed: PlayerSeed, package: Option<Arc<dtnext_data::Package>>) -> (String, tokio::task::JoinHandle<()>) {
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

#[tokio::test]
async fn build_returns_path_delta_and_no_gzip() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let pkg = package();
    if pkg.is_none() {
        eprintln!("skip: no package, build cost checks disabled");
        return;
    }
    let (base, _h) = start(seed_with_carbon(5), pkg).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/buildRoom"),
        r#"{"roomSlotId":"slot_25","roomId":"MANUFACTURE"}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        headers.get("content-encoding").is_none(),
        "房间交互小响应固定 identity"
    );
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let modified = &json["playerDataDelta"]["modified"];
    assert_eq!(
        modified.pointer("/building/roomSlots/slot_25/state"),
        Some(&serde_json::json!(1))
    );
    assert_eq!(
        modified.pointer("/building/roomSlots/slot_25/completeConstructTime"),
        Some(&serde_json::json!(TS + 1))
    );
    assert_eq!(modified.pointer("/inventory/3131"), Some(&serde_json::json!(4)));
    assert_eq!(
        modified.pointer("/building/status/labor/value"),
        Some(&serde_json::json!(215))
    );
    assert_eq!(json["playerDataDelta"]["deleted"], serde_json::json!({}));

    // 下一次全量同步能看到建造结果（缓存按 version 失效）。
    let (status, _, body) = post_raw(&client, &format!("{base}/account/syncData"), "{}", &AUTHED).await;
    assert_eq!(status, 200);
    let synced: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        synced.pointer("/user/building/roomSlots/slot_25/state"),
        Some(&serde_json::json!(1))
    );
    assert_eq!(
        synced.pointer("/user/building/roomSlots/slot_25/completeConstructTime"),
        Some(&serde_json::json!(TS + 1))
    );
    assert_eq!(
        synced.pointer("/user/inventory/3131"),
        Some(&serde_json::json!(4))
    );
}

#[tokio::test]
async fn build_without_materials_returns_empty_delta() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let pkg = package();
    if pkg.is_none() {
        eprintln!("skip: no package, build cost checks disabled");
        return;
    }
    let (base, _h) = start(seed(), pkg).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/buildRoom"),
        r#"{"roomSlotId":"slot_25","roomId":"MANUFACTURE"}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200, "业务拒绝仍是 HTTP 200");
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["playerDataDelta"]["modified"], serde_json::json!({}));

    let (_, _, body) = post_raw(&client, &format!("{base}/account/syncData"), "{}", &AUTHED).await;
    let synced: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        synced.pointer("/user/building/roomSlots/slot_25/state"),
        Some(&serde_json::json!(2)),
        "拒绝后槽位保持已建成"
    );
}

#[tokio::test]
async fn malformed_body_is_bad_request() {
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    for body in [
        r#"{}"#,
        r#"{"roomSlotId":"slot_25"}"#,
        r#"{"roomSlotId":"slot_25","roomId":7}"#,
        r#"not json"#,
    ] {
        let (status, _, bytes) =
            post_raw(&client, &format!("{base}/building/buildRoom"), body, &AUTHED).await;
        assert_eq!(status, 400, "body {body}");
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["code"], "BAD_REQUEST");
    }
}

#[tokio::test]
async fn build_requires_auth() {
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let (status, _, _) = post_raw(
        &client,
        &format!("{base}/building/buildRoom"),
        r#"{"roomSlotId":"slot_25","roomId":"MANUFACTURE"}"#,
        &[],
    )
    .await;
    assert_eq!(status, 401);
}
