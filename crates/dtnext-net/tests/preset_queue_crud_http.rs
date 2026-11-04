//! /building/addPresetQueue、deletePresetQueue、editPresetQueue 的 HTTP 层行为：
//! 200（不是 202）、delta、别名解析、同值空 delta、400/401。
//!
//! 真实存档缺失时只测协议形状（未知槽位 → 空 delta）。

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

const PLAIN: [(&str, &str); 3] = [
    ("uid", "alice"),
    ("secret", "dev-secret"),
    ("seqnum", "1"),
];

async fn sync_data(client: &HttpClient, base: &str) -> serde_json::Value {
    let (status, _, body) =
        post_raw(client, &format!("{base}/account/syncData"), "{}", &PLAIN).await;
    assert_eq!(status, 200);
    serde_json::from_slice(&body).unwrap()
}

fn queue_of(sync: &serde_json::Value, room_type: &str, slot: &str) -> Vec<Vec<i64>> {
    sync["user"]["building"]["rooms"][room_type][slot]["presetQueue"]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .map(|group| {
                    group
                        .as_array()
                        .map(|ids| ids.iter().filter_map(serde_json::Value::as_i64).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn preset_crud_returns_200_and_delta_without_gzip() {
    let (base, _handle) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    // add：带上显式列表，delta 里出现 presetQueue
    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/addPresetQueue"),
        r#"{"slotId":"slot_34","charInstIdList":[11,22,-1,-1,-1]}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200, "addPresetQueue must return 200, not 202");
    assert!(headers.get("content-encoding").is_none());
    let delta: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(delta.get("playerDataDelta").is_some());
    assert!(delta.get("ts").is_none());
    let groups = delta["playerDataDelta"]["modified"]["building"]["rooms"]["CONTROL"]["slot_34"]
        ["presetQueue"]
        .as_array()
        .expect("presetQueue path in delta");
    assert_eq!(groups.len(), 2);
    assert_eq!(
        groups[1].as_array().unwrap().iter().filter_map(serde_json::Value::as_i64).collect::<Vec<_>>(),
        vec![11, 22, -1, -1, -1]
    );

    // edit：把新增的组改掉
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/editPresetQueue"),
        r#"{"slotId":"slot_34","index":1,"queue":[5,6,-1,-1,-1]}"#,
        &PLAIN,
    )
    .await;
    assert_eq!(status, 200);
    let delta: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(delta["playerDataDelta"]["modified"]["building"]["rooms"]["CONTROL"]["slot_34"]
        ["presetQueue"]
        .is_array());

    // delete：删回一组
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/deletePresetQueue"),
        r#"{"roomSlotId":"slot_34","index":1}"#,
        &PLAIN,
    )
    .await;
    assert_eq!(status, 200);
    let delta: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(delta.get("playerDataDelta").is_some());

    let sync = sync_data(&client, &base).await;
    assert_eq!(
        queue_of(&sync, "CONTROL", "slot_34"),
        vec![vec![170, 190, 128, 278, 307]]
    );
}

#[tokio::test]
async fn empty_body_and_alias_are_accepted_with_empty_delta() {
    let (base, _handle) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    // 空体：slotId 缺省 → no-op，但仍然是 200 + 空 delta
    for path in ["addPresetQueue", "deletePresetQueue", "editPresetQueue"] {
        let (status, _, body) = post_raw(
            &client,
            &format!("{base}/building/{path}"),
            "{}",
            &PLAIN,
        )
        .await;
        assert_eq!(status, 200, "{path} with empty body");
        let delta: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(
            delta["playerDataDelta"]["modified"].as_object().unwrap().is_empty(),
            "{path} must be a no-op without slotId"
        );
    }

    // edit 缺 queue = no-op；同值 edit 也是空 delta
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/editPresetQueue"),
        r#"{"slotId":"slot_34","index":0}"#,
        &PLAIN,
    )
    .await;
    assert_eq!(status, 200);
    let delta: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(delta["playerDataDelta"]["modified"].as_object().unwrap().is_empty());

    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/editPresetQueue"),
        r#"{"slotId":"slot_34","index":0,"queue":[170,190,128,278,307]}"#,
        &PLAIN,
    )
    .await;
    assert_eq!(status, 200);
    let delta: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(delta["playerDataDelta"]["modified"].as_object().unwrap().is_empty());
}

#[tokio::test]
async fn malformed_body_is_bad_request() {
    let (base, _handle) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let cases = [
        ("addPresetQueue", "[]"),
        ("addPresetQueue", "1"),
        ("addPresetQueue", r#"{"slotId":5}"#),
        ("deletePresetQueue", r#"{"index":"x"}"#),
        ("editPresetQueue", r#"{"queue":"x"}"#),
        ("editPresetQueue", "not json"),
    ];
    for (path, body) in cases {
        let (status, _, raw) = post_raw(&client, &format!("{base}/building/{path}"), body, &PLAIN).await;
        assert_eq!(status, 400, "{path} body {body}");
        let parsed: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(parsed["code"], "BAD_REQUEST");
        assert_eq!(parsed["status"], 1);
    }
}

#[tokio::test]
async fn preset_crud_requires_auth() {
    let (base, _handle) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for path in ["addPresetQueue", "deletePresetQueue", "editPresetQueue"] {
        let (status, _, _) = post_raw(
            &client,
            &format!("{base}/building/{path}"),
            r#"{"slotId":"slot_34"}"#,
            &[],
        )
        .await;
        assert_eq!(status, 401, "{path} without secret");
    }
}
