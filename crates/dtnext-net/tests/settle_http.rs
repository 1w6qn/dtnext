//! /building/settleManufacture 的 HTTP 层行为：dev 鉴权、supplement、delta、400/401。
//!
//! 有真实存档时断言库存/房间变化，否则只验证协议形状。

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
const INV_3003: i64 = 2140;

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
        eprintln!("skip: 内容包不存在 {}", dir.display());
        return None;
    }
    Some(Arc::new(dtnext_data::Package::open(dir).expect("open package")))
}

async fn start(package: Option<Arc<dtnext_data::Package>>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let options = ShardOptions {
        package,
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

#[tokio::test]
async fn settle_stops_room_and_returns_delta() {
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: 存档不存在");
        return;
    }
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    // 带 Accept-Encoding: gzip，但 settle 响应固定 identity（与参考实现一致：小响应）。
    let headers = [
        ("uid", "alice"),
        ("secret", SECRET),
        ("seqnum", "1"),
        ("accept-encoding", "gzip"),
    ];

    let (status, resp_headers, body) = post_raw(
        &client,
        &format!("{base}/building/settleManufacture"),
        r#"{"roomSlotIdList":["slot_25"],"supplement":0}"#,
        &headers,
    )
    .await;
    assert_eq!(status, 200);
    assert!(
        resp_headers.get("content-encoding").is_none(),
        "settle 响应应为 identity（当前实现不 gzip 小响应）"
    );
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["supplement"], 1, "supplement = 请求里的房间数");
    assert!(json["playerDataDelta"].is_object());
    assert_eq!(
        json["playerDataDelta"]["modified"]["inventory"]["3003"],
        INV_3003 + 99,
        "免费配方 4 × 99 份 3003 入包"
    );
    let slot = &json["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"]["slot_25"];
    assert_eq!(slot["state"], 0, "supplement=0 → 计划耗尽后停止");
    assert_eq!(slot["formulaId"], "");
    assert_eq!(slot["outputSolutionCnt"], 0);
    assert_eq!(slot["processPoint"].as_f64(), Some(0.0));
}

#[tokio::test]
async fn settle_supplement_refills_room() {
    let Some(pkg) = package() else { return };
    if !std::path::Path::new(REAL_SAVE).is_file() {
        eprintln!("skip: 存档不存在");
        return;
    }
    let (base, _h) = start(Some(pkg)).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let headers = [("uid", "carol"), ("secret", SECRET), ("seqnum", "1")];

    let (status, _headers, body) = post_raw(
        &client,
        &format!("{base}/building/settleManufacture"),
        r#"{"roomSlotIdList":["slot_5"],"supplement":1}"#,
        &headers,
    )
    .await;
    assert_eq!(status, 200);
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["supplement"], 1);
    let slot = &json["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"]["slot_5"];
    // delta 只带变化路径：remain/output/processPoint。
    assert_eq!(slot["remainSolutionCnt"], 99);
    assert_eq!(slot["outputSolutionCnt"], 0);
    assert_eq!(slot["processPoint"].as_f64(), Some(0.0));
    assert_eq!(
        json["playerDataDelta"]["modified"]["inventory"]["3003"],
        INV_3003 + 99
    );

    // state/formulaId 未变化 → 从全量 syncData 校验仍在生产。
    let (status, _headers, body) = post_raw(
        &client,
        &format!("{base}/account/syncData"),
        "{}",
        &headers,
    )
    .await;
    assert_eq!(status, 200);
    let synced: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let room = &synced["user"]["building"]["rooms"]["MANUFACTURE"]["slot_5"];
    assert_eq!(room["state"], 1);
    assert_eq!(room["formulaId"], "4");
    assert_eq!(room["remainSolutionCnt"], 99);
    assert_eq!(room["outputSolutionCnt"], 0);
}

#[tokio::test]
async fn settle_body_edge_cases() {
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let headers = [("uid", "dave"), ("secret", SECRET), ("seqnum", "1")];

    // 空 body → 默认空 list / supplement 0 → supplement=0、空 delta。
    let (status, _headers, body) =
        post_raw(&client, &format!("{base}/building/settleManufacture"), "", &headers).await;
    assert_eq!(status, 200);
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["supplement"], 0);
    assert_eq!(json["playerDataDelta"]["modified"], serde_json::json!({}));
    assert_eq!(json["playerDataDelta"]["deleted"], serde_json::json!({}));

    // 空对象 → 同样空结算。
    let (status, _headers, body) = post_raw(
        &client,
        &format!("{base}/building/settleManufacture"),
        "{}",
        &headers,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["supplement"],
        0
    );

    // 未知 slotId：跳过但 supplement 仍为 list 长度。
    let (status, _headers, body) = post_raw(
        &client,
        &format!("{base}/building/settleManufacture"),
        r#"{"roomSlotIdList":["nope"]}"#,
        &headers,
    )
    .await;
    assert_eq!(status, 200);
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["supplement"], 1);
    assert_eq!(json["playerDataDelta"]["modified"], serde_json::json!({}));

    // 非法 JSON → 400。
    let (status, _headers, body) = post_raw(
        &client,
        &format!("{base}/building/settleManufacture"),
        "{not json",
        &headers,
    )
    .await;
    assert_eq!(status, 400);
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], 1);

    // 字段类型不对 → 400。
    let (status, _headers, _body) = post_raw(
        &client,
        &format!("{base}/building/settleManufacture"),
        r#"{"roomSlotIdList":"slot_25"}"#,
        &headers,
    )
    .await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn settle_requires_auth() {
    let (base, _h) = start(package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let url = format!("{base}/building/settleManufacture");

    let (status, _headers, body) = post_raw(&client, &url, "{}", &[]).await;
    assert_eq!(status, 401);
    let unauthorized: serde_json::Value = serde_json::from_slice(&body).unwrap();

    // 与 /building/sync 未鉴权响应保持同一形状（脚本会交叉核对 key 集合）。
    let (status, _headers, body) =
        post_raw(&client, &format!("{base}/building/sync"), "{}", &[]).await;
    assert_eq!(status, 401);
    let from_building: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let keys = |value: &serde_json::Value| -> Vec<String> {
        value
            .as_object()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default()
    };
    assert_eq!(keys(&unauthorized), keys(&from_building));

    let (status, _headers, _body) = post_raw(
        &client,
        &url,
        "{}",
        &[("uid", "alice"), ("secret", "wrong"), ("seqnum", "1")],
    )
    .await;
    assert_eq!(status, 401);
}
