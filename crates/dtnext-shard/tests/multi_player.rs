//! 同一分片内多玩家隔离：状态与 delta 缓存互不影响（不依赖内容包）。

use dtnext_shard::{PlayerSeed, ShardOptions, ShardRequest, ShardResult, ShardRouter};

async fn send<F>(router: &ShardRouter, uid: &str, make: F) -> serde_json::Value
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for(uid).send(make(tx)).unwrap();
    let reply = rx.await.unwrap().unwrap();
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn sync_data(router: &ShardRouter, uid: &str, ts: i64) -> serde_json::Value {
    let owned = uid.to_string();
    send(router, uid, move |reply| ShardRequest::SyncData {
        uid: owned,
        ts,
        accept_gzip: false,
        reply,
    })
    .await
}

async fn sync_status(router: &ShardRouter, uid: &str, ts: i64) -> serde_json::Value {
    let owned = uid.to_string();
    send(router, uid, move |reply| ShardRequest::SyncStatus {
        uid: owned,
        ts,
        reply,
    })
    .await
}

#[tokio::test]
async fn players_on_one_shard_keep_separate_state() {
    let router = ShardRouter::spawn(1, PlayerSeed::Minimal, ShardOptions::default()).unwrap();

    let a = sync_data(&router, "1001", 100).await;
    assert_eq!(a["user"]["pushFlags"]["status"], 100);
    let b = sync_data(&router, "1002", 200).await;
    assert_eq!(b["user"]["pushFlags"]["status"], 200);

    // 两人都各自全量下发过：syncStatus 应为空增量（没有把对方状态带进来）
    let sa = sync_status(&router, "1001", 100).await;
    assert!(sa["playerDataDelta"]["modified"].as_object().unwrap().is_empty());
    let sb = sync_status(&router, "1002", 200).await;
    assert!(sb["playerDataDelta"]["modified"].as_object().unwrap().is_empty());

    // 再次全量：各自状态保留自己的值，不会串号
    let a2 = sync_data(&router, "1001", 300).await;
    assert_eq!(a2["user"]["pushFlags"]["status"], 300);
    let b2 = sync_data(&router, "1002", 200).await;
    assert_eq!(b2["user"]["pushFlags"]["status"], 200);
    // 两人都是独立最小状态副本
    assert_eq!(a2["user"]["status"]["level"], b2["user"]["status"]["level"]);
}

#[tokio::test]
async fn unknown_uid_is_created_lazily() {
    let router = ShardRouter::spawn(2, PlayerSeed::Minimal, ShardOptions::default()).unwrap();
    let p = send(&router, "new-player", |reply| ShardRequest::SyncPushMessage {
        uid: "new-player".to_string(),
        ts: 500,
        reply,
    })
    .await;
    assert_eq!(p["now"], 500);
    assert_eq!(p["next"], 560);
    assert!(p["playerDataDelta"]["modified"].as_object().unwrap().is_empty());
}
