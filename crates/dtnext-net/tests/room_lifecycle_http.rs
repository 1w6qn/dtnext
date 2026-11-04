//! /building/upgradeRoom + completeUpgradeRoom + degradeRoom 的 HTTP 层：
//! 200/202 状态码、路径 delta、无 gzip、400/401。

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
const CARBON_3: &str = "3133";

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

fn load_save() -> Option<serde_json::Value> {
    match std::fs::read(REAL_SAVE) {
        Ok(bytes) => Some(serde_json::from_slice(&bytes).expect("parse save")),
        Err(err) => {
            eprintln!("skip: save not found ({err})");
            None
        }
    }
}

fn slot_mut<'a>(save: &'a mut serde_json::Value, slot: &str) -> &'a mut serde_json::Value {
    save.get_mut("building")
        .and_then(|value| value.get_mut("roomSlots"))
        .and_then(|value| value.get_mut(slot))
        .unwrap_or_else(|| panic!("roomSlots.{slot} missing"))
}

fn find_slot(save: &serde_json::Value, room_id: &str) -> String {
    save.get("building")
        .and_then(|value| value.get("roomSlots"))
        .and_then(|value| value.as_object())
        .and_then(|slots| {
            slots.iter().find_map(|(slot, data)| {
                (data.get("roomId").and_then(|id| id.as_str()) == Some(room_id))
                    .then(|| slot.clone())
            })
        })
        .unwrap_or_else(|| panic!("no {room_id} slot in save"))
}

fn seed_from(save: &serde_json::Value) -> PlayerSeed {
    PlayerSeed::Json(Arc::new(serde_json::to_vec(save).expect("encode save")))
}

/// 升级成功的前置：满配电力的存档里把一间 5 级宿舍降到 1 级腾出 55 点电力，
/// MANUFACTURE 槽位降到 2 级并补 5 个 3133。
fn seed_upgradable() -> Option<PlayerSeed> {
    let mut save = load_save()?;
    let dormitory = find_slot(&save, "DORMITORY");
    slot_mut(&mut save, &dormitory)["level"] = serde_json::json!(1);
    slot_mut(&mut save, "slot_25")["level"] = serde_json::json!(2);
    save.get_mut("inventory")
        .and_then(|value| value.as_object_mut())
        .expect("inventory") 
        .insert(CARBON_3.to_string(), serde_json::json!(5));
    Some(seed_from(&save))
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

fn client() -> HttpClient {
    Client::builder(TokioExecutor::new()).build_http()
}

const AUTHED: [(&str, &str); 3] = [
    ("uid", "alice"),
    ("secret", "dev-secret"),
    ("seqnum", "1"),
];

async fn sync_data(client: &HttpClient, url: &str) -> serde_json::Value {
    let (status, _, body) = post_raw(client, &format!("{url}/account/syncData"), "{}", &AUTHED).await;
    assert_eq!(status, 200);
    serde_json::from_slice(&body).expect("syncData json")
}

#[tokio::test]
async fn upgrade_returns_path_delta_and_no_gzip() {
    let Some(pkg) = package() else { return };
    let Some(seed) = seed_upgradable() else { return };
    let (url, _handle) = start(seed, Some(pkg)).await;
    let client = client();

    let (status, headers, body) = post_raw(
        &client,
        &format!("{url}/building/upgradeRoom"),
        r#"{"roomSlotId":"slot_25","targetLevel":3}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        headers.get("content-encoding").is_none(),
        "升级响应是固定 delta，不 gzip"
    );
    let delta: serde_json::Value = serde_json::from_slice(&body).expect("delta json");
    let changed = &delta["playerDataDelta"]["modified"];
    assert_eq!(changed["building"]["roomSlots"]["slot_25"]["level"], serde_json::json!(3));
    assert_eq!(changed["building"]["roomSlots"]["slot_25"]["state"], serde_json::json!(1));
    assert_eq!(changed["inventory"][CARBON_3], serde_json::json!(0));
    assert_eq!(changed["building"]["status"]["labor"]["value"], serde_json::json!(105));
    assert!(delta.get("ts").is_none(), "不返回 ts");

    let user = sync_data(&client, &url).await;
    assert_eq!(user["user"]["building"]["roomSlots"]["slot_25"]["level"], serde_json::json!(3));
}

#[tokio::test]
async fn complete_returns_202_and_refreshes_event() {
    let Some(pkg) = package() else { return };
    let Some(mut save) = load_save() else { return };
    slot_mut(&mut save, "slot_25")["state"] = serde_json::json!(1);
    slot_mut(&mut save, "slot_25")["completeConstructTime"] = serde_json::json!(TS - 10);
    let (url, _handle) = start(seed_from(&save), Some(pkg)).await;
    let client = client();

    let (status, headers, body) = post_raw(
        &client,
        &format!("{url}/building/completeUpgradeRoom"),
        "{}",
        &AUTHED,
    )
    .await;
    assert_eq!(status, 202, "参考实现 res.status(202)");
    assert!(headers.get("content-encoding").is_none());
    let delta: serde_json::Value = serde_json::from_slice(&body).expect("delta json");
    let changed = &delta["playerDataDelta"]["modified"];
    assert_eq!(changed["building"]["roomSlots"]["slot_25"]["state"], serde_json::json!(2));
    // TS 本地 16:53:20 → 下一个边界是次日 04:00。
    assert_eq!(changed["event"]["building"], serde_json::json!(1_760_040_000));
}

#[tokio::test]
async fn degrade_returns_level_delta_without_payback() {
    let Some(pkg) = package() else { return };
    let Some(mut save) = load_save() else { return };
    slot_mut(&mut save, "slot_25")["level"] = serde_json::json!(2);
    let (url, _handle) = start(seed_from(&save), Some(pkg)).await;
    let client = client();

    let (status, _, body) = post_raw(
        &client,
        &format!("{url}/building/degradeRoom"),
        r#"{"roomSlotId":"slot_25"}"#,
        &AUTHED,
    )
    .await;
    assert_eq!(status, 200);
    let delta: serde_json::Value = serde_json::from_slice(&body).expect("delta json");
    let changed = &delta["playerDataDelta"]["modified"];
    assert_eq!(changed["building"]["roomSlots"]["slot_25"]["level"], serde_json::json!(1));
    assert!(
        delta.get("payback").is_none(),
        "参考实现不返回 payback，客户端响应类型有但服务端不填"
    );

    let user = sync_data(&client, &url).await;
    assert_eq!(user["user"]["building"]["roomSlots"]["slot_25"]["level"], serde_json::json!(1));
    assert_eq!(user["user"]["building"]["roomSlots"]["slot_25"]["state"], serde_json::json!(2));
}

#[tokio::test]
async fn malformed_lifecycle_bodies_are_bad_requests() {
    let Some(pkg) = package() else { return };
    let Some(seed) = load_save().map(|save| seed_from(&save)) else { return };
    let (url, _handle) = start(seed, Some(pkg)).await;
    let client = client();

    let cases = [
        ("upgradeRoom", "{}"),
        ("upgradeRoom", r#"{"roomSlotId":"slot_25"}"#),
        ("upgradeRoom", r#"{"roomSlotId":"slot_25","targetLevel":"x"}"#),
        ("upgradeRoom", "not json"),
        ("degradeRoom", "{}"),
        ("degradeRoom", r#"{"targetLevel":1}"#),
        ("degradeRoom", r#"{"roomSlotId":7}"#),
    ];
    for (endpoint, body) in cases {
        let (status, _, bytes) = post_raw(
            &client,
            &format!("{url}/building/{endpoint}"),
            body,
            &AUTHED,
        )
        .await;
        assert_eq!(status, 400, "{endpoint} {body}");
        let json: serde_json::Value = serde_json::from_slice(&bytes).expect("error json");
        assert_eq!(json["code"], serde_json::json!("BAD_REQUEST"), "{endpoint} {body}");
    }

    // completeUpgradeRoom 不读请求体：空体/任意对象都走业务逻辑（202）。
    let (status, _, _) = post_raw(&client, &format!("{url}/building/completeUpgradeRoom"), "", &AUTHED).await;
    assert_eq!(status, 202);
}

#[tokio::test]
async fn lifecycle_endpoints_require_auth() {
    let Some(pkg) = package() else { return };
    let Some(seed) = load_save().map(|save| seed_from(&save)) else { return };
    let (url, _handle) = start(seed, Some(pkg)).await;
    let client = client();

    let cases = [
        ("upgradeRoom", r#"{"roomSlotId":"slot_25","targetLevel":3}"#),
        ("completeUpgradeRoom", "{}"),
        ("degradeRoom", r#"{"roomSlotId":"slot_25"}"#),
    ];
    for (endpoint, body) in cases {
        let (status, _, _) = post_raw(
            &client,
            &format!("{url}/building/{endpoint}"),
            body,
            &[("uid", "alice")],
        )
        .await;
        assert_eq!(status, 401, "{endpoint} 缺 secret 必须 401");
    }
}
