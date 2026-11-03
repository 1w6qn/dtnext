//! HTTP/1.1 keep-alive 回归：POST 处理器必须读完请求体再响应，否则 hyper 1.x 会关闭连接
//! （客户端按 HTTP/1.1 复用连接时会遇到 "connection closed" 抖动）。
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use dtnext_core::Clock;
use dtnext_net::{AuthMode, ServerState};
use dtnext_shard::{PlayerSeed, ShardOptions};

async fn start() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let clock = Clock::new(Some(1_700_000_000));
    let router =
        dtnext_shard::ShardRouter::spawn(1, PlayerSeed::Minimal, ShardOptions::default()).unwrap();
    let state = Arc::new(ServerState::new(
        "1".to_string(),
        "1".to_string(),
        "446".to_string(),
        AuthMode::Single,
        router,
    ));
    tokio::spawn(async move {
        let _ = dtnext_net::server::serve(listener, clock, state).await;
    });
    addr.to_string()
}

fn find_sub(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// 读一条完整 HTTP 响应（按 content-length 读 body），返回 (head, body)。
async fn read_response(stream: &mut TcpStream) -> (String, Vec<u8>) {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(pos) = find_sub(&buf, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..pos]).to_string();
            let content_length = head
                .lines()
                .find_map(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            let mut body = buf[pos + 4..].to_vec();
            while body.len() < content_length {
                let n = stream.read(&mut chunk).await.expect("read body");
                assert!(n > 0, "connection closed mid-body: {head}");
                body.extend_from_slice(&chunk[..n]);
            }
            body.truncate(content_length);
            return (head, body);
        }
        let n = stream.read(&mut chunk).await.expect("read head");
        assert!(
            n > 0,
            "server closed keep-alive connection after previous response"
        );
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// 发一条 POST。split=true 时先发头再 sleep 40ms 发 body，模拟 body 与头不在同一 TCP 段到达。
async fn send_post(
    stream: &mut TcpStream,
    path: &str,
    body: &str,
    uid: &str,
    secret: &str,
    split: bool,
) -> (String, Vec<u8>) {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nuid: {uid}\r\nsecret: {secret}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    if split {
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    stream.write_all(body.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    read_response(stream).await
}

#[tokio::test]
async fn post_handlers_keep_connection_alive() {
    let addr = start().await;
    let mut stream = TcpStream::connect(&addr).await.unwrap();

    // syncData 不消费 body：body 延迟到达时服务端若提前响应，hyper 会关闭连接
    let (head1, body1) = send_post(&mut stream, "/account/syncData", "{\"platform\":2}", "1", "1", true).await;
    assert!(head1.starts_with("HTTP/1.1 200"), "syncData status: {head1}");
    assert!(body1.starts_with(b"{"), "syncData body: {body1:?}");

    let (head2, _) = send_post(&mut stream, "/account/syncStatus", "{}", "1", "1", true).await;
    assert!(head2.starts_with("HTTP/1.1 200"), "syncStatus status: {head2}");

    let (head3, _) = send_post(&mut stream, "/account/syncPushMessage", "{}", "1", "1", false).await;
    assert!(head3.starts_with("HTTP/1.1 200"), "syncPushMessage status: {head3}");

    // useItem 已读 body；无 package 时预期 400/503，但连接必须仍可复用
    let (head4, _) = send_post(
        &mut stream,
        "/user/useItem",
        "{\"itemId\":\"no_such_item\",\"count\":1}",
        "1",
        "1",
        false,
    )
    .await;
    assert!(
        head4.starts_with("HTTP/1.1 400") || head4.starts_with("HTTP/1.1 503"),
        "useItem status: {head4}"
    );

    // 401 分支也要先耗尽 body，连接才可复用
    let (head5, _) = send_post(&mut stream, "/account/syncData", "{\"platform\":2}", "1", "bad", true).await;
    assert!(head5.starts_with("HTTP/1.1 401"), "bad secret status: {head5}");

    let (head6, _) = send_post(&mut stream, "/account/syncStatus", "{}", "1", "1", false).await;
    assert!(head6.starts_with("HTTP/1.1 200"), "after 401 status: {head6}");
}
