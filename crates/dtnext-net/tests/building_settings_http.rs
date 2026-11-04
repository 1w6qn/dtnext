//! /building/changeBGM 与 /building/setBuildingAssist 的 HTTP 层：
//! dev 鉴权、路径 delta（无 ts、不 gzip）、业务拒绝 400、畸形 body 400、缺 secret 401。
//!
//! 真实存档是已解锁 bgm_bg_default、助战位 [309,302,47,294,259]；内容包缺失时 changeBGM 一律拒绝
//! （fail-closed），所以涉及音乐的用例都要求内容包存在。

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

fn seed() -> PlayerSeed {
    match std::fs::read(REAL_SAVE) {
        Ok(bytes) => PlayerSeed::Json(Arc::new(bytes)),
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
async fn change_bgm_returns_delta_and_no_gzip() {
    let pkg = package();
    if pkg.is_none() {
        eprintln!("skip: no package");
        return;
    }
    let (base, _h) = start(seed(), pkg).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/changeBGM"),
        r#"{"musicId":"bgm_bg_default"}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(headers.get("content-encoding").is_none());
    let body = json(&body);
    assert!(body.get("ts").is_none(), "delta 响应不带 ts: {body}");
    assert_eq!(
        body.pointer("/playerDataDelta/modified/building/music/selected"),
        Some(&serde_json::json!("bgm_bg_default"))
    );
    let state = sync_data(&client, &base).await;
    assert_eq!(
        state.pointer("/user/building/music/selected"),
        Some(&serde_json::json!("bgm_bg_default"))
    );
    // 同值再设：空增量（不改 state）。
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/changeBGM"),
        r#"{"musicId":"bgm_bg_default"}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(json(&body).pointer("/playerDataDelta/modified"), Some(&serde_json::json!({})));
}

#[tokio::test]
async fn change_bgm_unknown_track_is_bad_request() {
    let pkg = package();
    if pkg.is_none() {
        eprintln!("skip: no package");
        return;
    }
    let (base, _h) = start(seed(), pkg).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/changeBGM"),
        r#"{"musicId":"bgm_not_a_real_track"}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(json(&body)["code"], serde_json::json!("BGM_UNKNOWN"));
}

#[tokio::test]
async fn set_assist_returns_delta_and_moves_char() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/setBuildingAssist"),
        r#"{"type":0,"charInstId":47}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(headers.get("content-encoding").is_none());
    let body = json(&body);
    assert_eq!(
        body.pointer("/playerDataDelta/modified/building/assist"),
        Some(&serde_json::json!([47, 302, -1, 294, 259]))
    );
    let state = sync_data(&client, &base).await;
    assert_eq!(
        state.pointer("/user/building/assist"),
        Some(&serde_json::json!([47, 302, -1, 294, 259]))
    );
}

#[tokio::test]
async fn set_assist_unknown_inst_is_bad_request() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: save not found");
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/setBuildingAssist"),
        r#"{"type":0,"charInstId":987654321}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(json(&body)["code"], serde_json::json!("CHAR_INST_NOT_FOUND"));
}

#[tokio::test]
async fn malformed_body_is_bad_request() {
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let cases: [(&str, &str); 6] = [
        ("/building/changeBGM", "{}"),
        ("/building/changeBGM", r#"{"musicId":5}"#),
        ("/building/changeBGM", "not json"),
        ("/building/setBuildingAssist", r#"{"type":0}"#),
        ("/building/setBuildingAssist", r#"{"type":"x","charInstId":47}"#),
        ("/building/setBuildingAssist", "[]"),
    ];
    for (path, body) in cases {
        let (status, _, raw) = post_raw(&client, &format!("{base}{path}"), body, &AUTHED).await;
        assert_eq!(status, 400, "{path} {body}");
        assert_eq!(json(&raw)["code"], serde_json::json!("BAD_REQUEST"), "{path} {body}");
    }
}

#[tokio::test]
async fn settings_require_auth() {
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for (path, body) in [
        ("/building/changeBGM", r#"{"musicId":"bgm_bg_default"}"#),
        ("/building/setBuildingAssist", r#"{"type":0,"charInstId":47}"#),
    ] {
        let (status, _, raw) = post_raw(&client, &format!("{base}{path}"), body, &[]).await;
        assert_eq!(status, 401, "{path}");
        assert_eq!(json(&raw)["status"], serde_json::json!(401), "{path}");
    }
}
