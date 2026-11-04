//! /building/sync 的 HTTP 层行为：dev 鉴权、gzip、缓存一致性、401。
//!
//! 有真实存档时用真实 building（312 个 chars），否则退化为 minimal 种子。

use std::io::Read;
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

async fn start() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = dtnext_shard::ShardRouter::spawn(1, seed(), ShardOptions::default()).unwrap();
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

fn gunzip(bytes: &[u8]) -> Vec<u8> {
    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).unwrap();
    out
}

#[tokio::test]
async fn building_sync_flow() {
    let has_real = std::path::Path::new(REAL_SAVE).exists();
    let (base, _h) = start().await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let auth = [("uid", "alice"), ("secret", SECRET), ("seqnum", "1")];
    let mut gzip_headers = auth.to_vec();
    gzip_headers.push(("accept-encoding", "gzip"));

    // dev 登录：token 即 uid，secret 统一为 dev_secret
    let (status, _headers, login) =
        post_raw(&client, &format!("{base}/account/login"), r#"{"token":"alice"}"#, &[]).await;
    assert_eq!(status, 200);
    let login: serde_json::Value = serde_json::from_slice(&login).unwrap();
    assert_eq!(login["result"], 0);
    assert_eq!(login["uid"], "alice");
    assert_eq!(login["secret"], SECRET);

    // gzip 响应：Content-Encoding=gzip、魔数 1f 8b
    let (status, headers, gzipped) = post_raw(
        &client,
        &format!("{base}/building/sync"),
        r#"{}"#,
        &gzip_headers,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(headers.get("content-encoding").unwrap(), "gzip");
    assert_eq!(&gzipped[..2], &[0x1f, 0x8b]);
    let identity = gunzip(&gzipped);
    assert!(identity.len() > 100_000, "identity {} bytes", identity.len());

    let body: serde_json::Value = serde_json::from_slice(&identity).unwrap();
    assert_eq!(body["ts"], TS);
    let building = &body["playerDataDelta"]["modified"]["building"];
    assert!(building.is_object(), "modified.building missing: {body}");
    assert!(body["playerDataDelta"]["modified"]["event"]["building"].is_i64());
    let event = body["playerDataDelta"]["modified"]["event"]["building"].as_i64().unwrap();
    assert!(event > TS, "event.building {event} must schedule a future sync");
    let chars = building["chars"].as_object().expect("chars object");
    let rooms = building["rooms"].as_object().expect("rooms object");
    if has_real {
        assert_eq!(chars.len(), 312);
        assert!(!rooms.is_empty());
    }
    // rooms 按类型分组（rooms.MANUFACTURE.slot_25.completeWorkTime）；所有倒计时
    // 都必须是 -1 或未来时刻，否则客户端会立刻重试 sync。
    let mut checked = 0;
    for rooms_by_type in rooms.values() {
        let Some(rooms_by_type) = rooms_by_type.as_object() else {
            continue;
        };
        for room in rooms_by_type.values() {
            if let Some(cwt) = room.get("completeWorkTime").and_then(|v| v.as_i64()) {
                assert!(cwt == -1 || cwt >= TS, "completeWorkTime {cwt} < ts {TS}");
                checked += 1;
            }
        }
    }
    if has_real {
        assert!(checked > 0, "no completeWorkTime checked");
    }

    // 同一 ts 重复请求：完全相同的字节（缓存命中且 tick 幂等）
    let (status, _headers, again) = post_raw(
        &client,
        &format!("{base}/building/sync"),
        r#"{}"#,
        &gzip_headers,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(again, gzipped);

    // identity 响应与 gzip 解压体逐字节一致
    let (status, headers, identity2) = post_raw(
        &client,
        &format!("{base}/building/sync"),
        r#"{}"#,
        &auth,
    )
    .await;
    assert_eq!(status, 200);
    assert!(headers.get("content-encoding").is_none());
    assert_eq!(identity2, identity);

    // 未鉴权 / 错 secret -> 401
    let (status, _, unauthorized) =
        post_raw(&client, &format!("{base}/building/sync"), r#"{}"#, &[]).await;
    assert_eq!(status, 401);
    let json: serde_json::Value = serde_json::from_slice(&unauthorized).unwrap();
    assert_eq!(json["status"], 401);
    let (status, _, _) = post_raw(
        &client,
        &format!("{base}/building/sync"),
        r#"{}"#,
        &[("uid", "alice"), ("secret", "wrong")],
    )
    .await;
    assert_eq!(status, 401);

    // 另一个玩家也能独立请求（分片按 uid 路由）
    let (status, _, bob) = post_raw(
        &client,
        &format!("{base}/building/sync"),
        r#"{}"#,
        &[("uid", "bob"), ("secret", SECRET)],
    )
    .await;
    assert_eq!(status, 200);
    let bob: serde_json::Value = serde_json::from_slice(&bob).unwrap();
    assert_eq!(bob["ts"], TS);
}
