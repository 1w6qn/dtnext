//! 分片侧的同步缓存与 delta 清空行为。

use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

async fn roundtrip<F>(router: &ShardRouter, make: F) -> ShardReply
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for("1").send(make(tx)).unwrap();
    rx.await.unwrap().unwrap()
}

#[tokio::test]
async fn sync_data_is_cached_and_clears_delta() {
    let router = ShardRouter::spawn(2, PlayerSeed::Minimal, ShardOptions::default()).unwrap();
    let ts = 1_700_000_000i64;

    let first = roundtrip(&router, |reply| ShardRequest::SyncData {
        uid: "1".to_string(),
        ts,
        accept_gzip: false,
        reply,
    })
    .await;
    assert!(!first.gzip);
    let json: serde_json::Value = serde_json::from_slice(&first.bytes).unwrap();
    assert_eq!(json["ts"], ts);
    assert_eq!(json["user"]["pushFlags"]["status"], ts);

    // 同 (ts, version) 命中字节缓存：内容相同
    let second = roundtrip(&router, |reply| ShardRequest::SyncData {
        uid: "1".to_string(),
        ts,
        accept_gzip: false,
        reply,
    })
    .await;
    assert_eq!(first.bytes, second.bytes);

    // gzip 也走缓存，解压后与 identity 一致
    let gz = roundtrip(&router, |reply| ShardRequest::SyncData {
        uid: "1".to_string(),
        ts,
        accept_gzip: true,
        reply,
    })
    .await;
    assert!(gz.gzip);
    assert!(gz.bytes.len() < first.bytes.len());
    let mut decoder = flate2::read::GzDecoder::new(&gz.bytes[..]);
    let mut plain = Vec::new();
    std::io::Read::read_to_end(&mut decoder, &mut plain).unwrap();
    assert_eq!(plain, first.bytes);

    // 全量下发后 delta 已清空
    let status = roundtrip(&router, |reply| ShardRequest::SyncStatus {
        uid: "1".to_string(),
        ts,
        reply,
    })
    .await;
    let status: serde_json::Value = serde_json::from_slice(&status.bytes).unwrap();
    assert_eq!(status["ts"], ts);
    assert!(status["playerDataDelta"]["modified"]
        .as_object()
        .unwrap()
        .is_empty());

    // ts 变化 -> 重新装配，pushFlags.status 跟着走
    let next_ts = ts + 60;
    let third = roundtrip(&router, |reply| ShardRequest::SyncData {
        uid: "1".to_string(),
        ts: next_ts,
        accept_gzip: false,
        reply,
    })
    .await;
    assert_ne!(first.bytes, third.bytes);
    let json: serde_json::Value = serde_json::from_slice(&third.bytes).unwrap();
    assert_eq!(json["user"]["pushFlags"]["status"], next_ts);

    // push 消息时间窗
    let push = roundtrip(&router, |reply| ShardRequest::SyncPushMessage {
        uid: "1".to_string(),
        ts: next_ts,
        reply,
    })
    .await;
    let push: serde_json::Value = serde_json::from_slice(&push.bytes).unwrap();
    assert_eq!(push["now"], next_ts);
    assert_eq!(push["next"], next_ts + 60);
}
