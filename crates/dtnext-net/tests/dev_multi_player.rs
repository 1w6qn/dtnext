//! dev 鉴权模式：登录 token 即 uid，多个玩家经 HTTP 走同一分片互不串扰。

use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use tokio::net::TcpListener;

use dtnext_core::Clock;
use dtnext_net::{AuthMode, ServerState};
use dtnext_shard::{PlayerSeed, ShardOptions};

type HttpClient = Client<hyper_util::client::legacy::connect::HttpConnector, Full<Bytes>>;

async fn start() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = dtnext_shard::ShardRouter::spawn(
        1,
        PlayerSeed::Minimal,
        ShardOptions::default(),
    )
    .unwrap();
    let state = Arc::new(ServerState::new(
        "1".to_string(),
        "1".to_string(),
        "446".to_string(),
        AuthMode::Dev,
        router,
    ));
    let clock = Clock::new(Some(1_700_000_000));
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
) -> (u16, serde_json::Value) {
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
    let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

#[tokio::test]
async fn dev_login_uses_token_as_uid() {
    let (base, _h) = start().await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();

    let (status, login) = post(
        &client,
        &format!("{base}/account/login"),
        r#"{"token":"alice"}"#,
        &[],
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(login["result"], 0);
    assert_eq!(login["uid"], "alice");
    assert_eq!(login["secret"], "1");

    // 非法 uid 模板（空格/中文/空串）登录失败
    for token in ["", " ", "阿里斯", "a b"] {
        let body = format!(r#"{{"token":{}}}"#, serde_json::to_string(token).unwrap());
        let (_, login) = post(&client, &format!("{base}/account/login"), &body, &[]).await;
        assert_eq!(login["result"], 3, "token {token:?} should fail");
        assert!(login.get("uid").is_none());
    }
}

#[tokio::test]
async fn two_dev_players_are_isolated_over_http() {
    let (base, _h) = start().await;
    let client: HttpClient = Client::builder(TokioExecutor::new()).build_http();
    let ts = 1_700_000_000i64;
    let alice = [("uid", "alice"), ("secret", "1"), ("seqnum", "1")];
    let bob = [("uid", "bob"), ("secret", "1"), ("seqnum", "1")];

    let (status, sync_a) = post(
        &client,
        &format!("{base}/account/syncData"),
        r#"{"platform":2}"#,
        &alice,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(sync_a["user"]["pushFlags"]["status"], ts);
    assert_eq!(sync_a["user"]["status"]["nickName"], "Doctor");

    let (status, sync_b) = post(
        &client,
        &format!("{base}/account/syncData"),
        r#"{"platform":2}"#,
        &bob,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(sync_b["user"]["pushFlags"]["status"], ts);

    // 双方的全量下发都各自清空 delta；对方的请求不产生跨界增量
    let (status, status_a) = post(
        &client,
        &format!("{base}/account/syncStatus"),
        r#"{}"#,
        &alice,
    )
    .await;
    assert_eq!(status, 200);
    assert!(status_a["playerDataDelta"]["modified"]
        .as_object()
        .unwrap()
        .is_empty());
    let (_, status_b) = post(
        &client,
        &format!("{base}/account/syncStatus"),
        r#"{}"#,
        &bob,
    )
    .await;
    assert!(status_b["playerDataDelta"]["modified"]
        .as_object()
        .unwrap()
        .is_empty());

    // secret 错误 → 401；未知 dev uid（合法格式）→ 200（按需建号）
    let (status, _) = post(
        &client,
        &format!("{base}/account/syncData"),
        r#"{"platform":2}"#,
        &[("uid", "alice"), ("secret", "wrong")],
    )
    .await;
    assert_eq!(status, 401);
    let (status, carol) = post(
        &client,
        &format!("{base}/account/syncData"),
        r#"{"platform":2}"#,
        &[("uid", "carol"), ("secret", "1")],
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(carol["user"]["pushFlags"]["status"], ts);
}
