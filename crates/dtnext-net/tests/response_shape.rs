//! 响应形状一致性：每个已实现端点返回的 JSON 顶层键必须落在客户端响应类声明的字段集合里。
//!
//! 声明来自 `contracts/type-map.json`（客户端 2.7.71 反编译类 + 基类链展开），生成进
//! `dtnext_contract::types`；状态码来自 `contracts/endpoints.json`（生成进 `Endpoint::status`）。
//! 目的是让「服务端手写字节」与「客户端类型」的漂移在测试里暴露，而不是等客户端崩。
//!
//! 已知且有意保留的多余键写在 `EXTRA_KEYS` 里，每条都要有证据。

use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::header::HeaderMap;
use hyper::Request;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use tokio::net::TcpListener;

use dtnext_contract::Method;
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

async fn start() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let options = ShardOptions {
        package: package(),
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

const AUTHED: [(&str, &str); 3] = [
    ("uid", "alice"),
    ("secret", "dev-secret"),
    ("seqnum", "1"),
];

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

/// 每个已实现 POST 端点的一组合法（可能业务被拒）请求体：这里只关心响应形状。
const CASES: &[(&str, &str)] = &[
    ("/account/login", r#"{"token":"alice"}"#),
    ("/account/syncData", "{}"),
    ("/account/syncStatus", "{}"),
    ("/account/syncPushMessage", "{}"),
    ("/user/useItem", r#"{"itemId":"30011","instId":0,"cnt":1}"#),
    ("/building/sync", "{}"),
    ("/building/settleManufacture", r#"{"roomSlotIdList":[],"supplement":0}"#),
    ("/building/assignChar", r#"{"roomSlotId":"slot_99","charInstIdList":[-1]}"#),
    ("/building/batchChangeWorkChar", "{}"),
    ("/building/batchRestChar", "{}"),
    ("/building/buildRoom", r#"{"roomSlotId":"slot_99","roomId":"MANUFACTURE"}"#),
    ("/building/changeBGM", r#"{"musicId":"bgm_bg_default"}"#),
    ("/building/setBuildingAssist", r#"{"type":0,"charInstId":47}"#),
    (
        "/building/changeManufactureSolution",
        r#"{"roomSlotId":"slot_99","targetFormulaId":"1","solutionCount":1}"#,
    ),
    ("/building/upgradeRoom", r#"{"roomSlotId":"slot_99","targetLevel":1}"#),
    ("/building/completeUpgradeRoom", "{}"),
    ("/building/degradeRoom", r#"{"roomSlotId":"slot_99"}"#),
    ("/building/useOnePresetQueue", r#"{"slotId":"slot_99"}"#),
    (
        "/building/addPresetQueue",
        r#"{"slotId":"slot_99","charInstIdList":[11,-1,-1]}"#,
    ),
    ("/building/deletePresetQueue", r#"{"slotId":"slot_99","index":0}"#),
    (
        "/building/editPresetQueue",
        r#"{"slotId":"slot_99","index":0,"charInstIdList":[11,-1,-1]}"#,
    ),
    ("/building/workshopSynthesis", r#"{"formulaId":"1","times":1}"#),
];

/// 服务里有意多发的键（客户端类未声明但协议需要）：(path, key) -> 证据。
const EXTRA_KEYS: &[(&str, &str)] = &[
    // 官方 syncData 在玩家初始化响应外层再带一个空的 playerDataDelta（参考实现同样发）；
    // 客户端 SyncDataResponse 的类只声明 user/result/ts，多余空 delta 被忽略。
    ("/account/syncData", "playerDataDelta"),
    // 官方 syncStatus 同样带 result 空对象（参考实现 routes 里 result:{}）。
    ("/account/syncStatus", "result"),
];

fn is_declared(path: &str, key: &str) -> bool {
    dtnext_contract::types::find(path)
        .map(|mapping| mapping.response_fields.iter().any(|field| field.name == key))
        .unwrap_or(false)
}

#[tokio::test]
async fn every_implemented_post_endpoint_matches_the_declared_response_fields() {
    let (base, _handle) = start().await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let mut checked = 0usize;
    for (path, body) in CASES {
        let endpoint = dtnext_contract::find_endpoint(Method::Post, path)
            .unwrap_or_else(|| panic!("{path} is not in the contract manifest"));
        assert!(endpoint.implemented, "{path} must be implemented");
        let (status, headers, bytes) = post_raw(&client, &format!("{base}{path}"), body, &AUTHED).await;
        assert_eq!(
            status, endpoint.status,
            "{path}: body={}",
            String::from_utf8_lossy(&bytes)
        );
        assert!(!headers.contains_key("content-encoding"), "{path} must not gzip without Accept-Encoding");
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|err| panic!("{path}: response is not JSON ({err}): {}", String::from_utf8_lossy(&bytes)));
        let object = value
            .as_object()
            .unwrap_or_else(|| panic!("{path}: response is not a JSON object: {}", String::from_utf8_lossy(&bytes)));
        let Some(mapping) = dtnext_contract::types::find(path) else {
            continue;
        };
        if mapping.response_fields.is_empty() {
            continue;
        }
        checked += 1;
        for key in object.keys() {
            if is_declared(path, key) {
                continue;
            }
            let allowed = EXTRA_KEYS.iter().any(|(p, k)| *p == *path && *k == key);
            assert!(
                allowed,
                "{path}: response key {key:?} is not declared by client class {:?} (declared: {:?}); body={}",
                mapping.response,
                mapping.response_fields.iter().map(|f| f.name).collect::<Vec<_>>(),
                String::from_utf8_lossy(&bytes)
            );
        }
        if mapping.envelope == dtnext_contract::EnvelopeKind::Delta {
            assert!(object.contains_key("playerDataDelta"), "{path}: delta envelope without playerDataDelta");
        }
    }
    assert!(checked >= 15, "expected to check most implemented endpoints, checked {checked}");
}

#[tokio::test]
async fn server_time_endpoints_return_a_plain_number() {
    let (base, _handle) = start().await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for path in ["/general/v1/server_time", "/auth/general/v1/server_time"] {
        let endpoint = dtnext_contract::find_endpoint(Method::Get, path)
            .unwrap_or_else(|| panic!("{path} is not in the contract manifest"));
        let req = Request::builder()
            .method("GET")
            .uri(format!("{base}{path}"))
            .body(Full::new(Bytes::new()))
            .unwrap();
        let resp = client.request(req).await.unwrap();
        assert_eq!(resp.status().as_u16(), endpoint.status, "{path}");
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let value: serde_json::Value = serde_json::from_slice(&bytes).expect("server_time json");
        assert_eq!(value["status"], 0, "{path}: {value}");
        assert_eq!(value["msg"], "OK", "{path}: {value}");
        assert_eq!(value["data"]["serverTime"], TS, "{path} must report the frozen time");
    }
}
