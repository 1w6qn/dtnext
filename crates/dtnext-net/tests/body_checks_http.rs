//! 请求体值域校验（contract/endpoints.json 的 check 段生成到 parse 里）在 HTTP 层的行为：
//! 违反约束与类型错误同层 → 400 BAD_REQUEST，body 与其它解析错误逐字节一致；
//! 鉴权在解析之前（缺 secret 仍是 401）。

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
const BAD_REQUEST_BODY: &str = "{\"status\":1,\"msg\":\"请求体格式错误\",\"code\":\"BAD_REQUEST\"}";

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

async fn post(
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

fn assert_bad_request(status: u16, body: &[u8], label: &str) {
    assert_eq!(status, 400, "{label}: expected 400, body {}", String::from_utf8_lossy(body));
    assert_eq!(
        String::from_utf8_lossy(body),
        BAD_REQUEST_BODY,
        "{label}: parse errors must share the unified body"
    );
}

#[tokio::test]
async fn use_item_count_out_of_range_is_bad_request() {
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    for body in [
        r#"{"itemId":"30011","instId":1,"cnt":0}"#,
        r#"{"itemId":"30011","instId":1,"cnt":-5}"#,
        r#"{"itemId":"30011","instId":1,"count":0}"#,
    ] {
        let (status, headers, bytes) =
            post(&client, &format!("{base}/user/useItem"), body, &AUTHED).await;
        assert!(headers.get("content-encoding").is_none());
        assert_bad_request(status, &bytes, body);
    }
}

#[tokio::test]
async fn change_bgm_music_id_length_is_bad_request() {
    let pkg = package();
    if pkg.is_none() {
        eprintln!("skip: no package");
        return;
    }
    let (base, _h) = start(seed(), pkg).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let empty = r#"{"musicId":""}"#;
    let (status, _, bytes) = post(&client, &format!("{base}/building/changeBGM"), empty, &AUTHED).await;
    assert_bad_request(status, &bytes, empty);

    let too_long = format!("{{\"musicId\":\"{}\"}}", "b".repeat(129));
    let (status, _, bytes) = post(&client, &format!("{base}/building/changeBGM"), &too_long, &AUTHED).await;
    assert_bad_request(status, &bytes, "129-char musicId");

    // 128 字符通过校验（随后由音乐表判定未知 → 业务错误，不是解析错误）。
    let allowed = format!("{{\"musicId\":\"{}\"}}", "b".repeat(128));
    let (status, _, bytes) = post(&client, &format!("{base}/building/changeBGM"), &allowed, &AUTHED).await;
    assert_eq!(status, 400, "unknown track is a business 400: {}", String::from_utf8_lossy(&bytes));
    let body = String::from_utf8_lossy(&bytes);
    assert!(
        body.contains("BGM_UNKNOWN"),
        "128 chars must pass the length check and fall through to the music table: {body}"
    );
}

#[tokio::test]
async fn value_checks_run_after_authentication() {
    let (base, _h) = start(seed(), package()).await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    // 没有 secret：先 401，不会被解析错误抢先。
    let (status, _, _) = post(
        &client,
        &format!("{base}/building/changeBGM"),
        r#"{"musicId":""}"#,
        &[("uid", "alice")],
    )
    .await;
    assert_eq!(status, 401);
}
