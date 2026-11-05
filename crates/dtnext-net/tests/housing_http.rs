//! /building/setPrivateDormOwner 与 /building/cleanRoomSlot 的 HTTP 层：
//! dev 鉴权、路径 delta（无 ts、不 gzip）、charInsId/charInstId 双拼写、畸形 body 400、缺 secret 401。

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

fn skip_if_missing() -> bool {
    if !std::path::Path::new(REAL_SAVE).is_file() || package().is_none() {
        eprintln!("skip: save or package missing");
        return true;
    }
    false
}

#[tokio::test]
async fn set_private_dorm_owner_returns_delta_and_no_gzip() {
    if skip_if_missing() {
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    // 客户端真实字段名是 charInsId（大 S）。
    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/setPrivateDormOwner"),
        r#"{"slotId":"slot_47","charInsId":81}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(headers.get("content-encoding").is_none());
    let body = json(&body);
    assert!(body.get("ts").is_none(), "delta 响应不带 ts: {body}");
    assert_eq!(
        body.pointer("/playerDataDelta/modified/building/rooms/PRIVATE/slot_47/owners"),
        Some(&serde_json::json!([81]))
    );
    assert_eq!(
        body.pointer("/playerDataDelta/modified/building/chars/81/privateRooms"),
        Some(&serde_json::json!(["slot_47"]))
    );
    let state = sync_data(&client, &base).await;
    assert_eq!(
        state.pointer("/user/building/rooms/PRIVATE/slot_47/owners"),
        Some(&serde_json::json!([81]))
    );
}

#[tokio::test]
async fn set_private_dorm_owner_accepts_compat_char_inst_id() {
    if skip_if_missing() {
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, _, body) = post_raw(
        &client,
        &format!("{base}/building/setPrivateDormOwner"),
        r#"{"slotId":"slot_44","charInstId":81}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    let body = json(&body);
    assert_eq!(
        body.pointer("/playerDataDelta/modified/building/rooms/PRIVATE/slot_44/owners"),
        Some(&serde_json::json!([81]))
    );
}

#[tokio::test]
async fn clean_room_slot_returns_delta_and_recomputes_scales() {
    if skip_if_missing() {
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let (status, headers, body) = post_raw(
        &client,
        &format!("{base}/building/cleanRoomSlot"),
        r#"{"roomSlotId":"slot_28"}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(headers.get("content-encoding").is_none());
    let body = json(&body);
    assert!(body.get("ts").is_none(), "delta 响应不带 ts: {body}");
    assert_eq!(
        body.pointer("/playerDataDelta/modified/building/roomSlots/slot_28/charInstIds"),
        Some(&serde_json::json!([-1, -1, -1, -1, -1]))
    );
    assert_eq!(
        body.pointer("/playerDataDelta/modified/building/chars/27/changeScale"),
        Some(&serde_json::json!(0))
    );
}

#[tokio::test]
async fn set_private_dorm_owner_malformed_body_is_bad_request() {
    if skip_if_missing() {
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for body in [
        "{}",
        r#"{"slotId":1}"#,
        r#"{"slotId":"slot_47","charInsId":1.5}"#,
        "[]",
        "not json",
    ] {
        let (status, _, raw) = post_raw(
            &client,
            &format!("{base}/building/setPrivateDormOwner"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(json(&raw)["code"], serde_json::json!("BAD_REQUEST"), "{body}");
    }
}

#[tokio::test]
async fn clean_room_slot_malformed_body_is_bad_request() {
    if skip_if_missing() {
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for body in ["{}", r#"{"roomSlotId":123}"#, "[]", "not json"] {
        let (status, _, raw) = post_raw(
            &client,
            &format!("{base}/building/cleanRoomSlot"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(json(&raw)["code"], serde_json::json!("BAD_REQUEST"), "{body}");
    }
}

#[tokio::test]
async fn housing_endpoints_require_auth() {
    if skip_if_missing() {
        return;
    }
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for (path, body) in [
        ("/building/setPrivateDormOwner", r#"{"slotId":"slot_47","charInsId":81}"#),
        ("/building/cleanRoomSlot", r#"{"roomSlotId":"slot_28"}"#),
    ] {
        let (status, _, raw) = post_raw(&client, &format!("{base}{path}"), body, &[]).await;
        assert_eq!(status, 401, "{path}");
        assert_eq!(json(&raw)["status"], serde_json::json!(401), "{path}");
    }
}
