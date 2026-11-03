//! 分片端到端：useItem → delta → 全量缓存失效。
//! 内容包缺失时跳过（纯代码仓库不依赖 65MB 内容包）。

use std::path::PathBuf;
use std::sync::Arc;

use dtnext_data::Package;
use dtnext_shard::{
    PlayerSeed, ShardError, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter,
};
use dtnext_state::PlayerState;

const HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_700_000_000;
const UID: &str = "1";

fn open_pkg() -> Option<Arc<Package>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/pkg")
        .join(HASH);
    if !dir.join("manifest.json").is_file() {
        eprintln!("skip: 内容包不存在 {}", dir.display());
        return None;
    }
    Some(Arc::new(Package::open(dir).expect("open package")))
}

/// 以种子模板方式提供初始状态：每个玩家独立解析，互不共享。
fn seed() -> PlayerSeed {
    let mut state = PlayerState::default_minimal();
    state.set_i64(&["inventory", "30011"], 10).unwrap();
    state
        .set_i64(&["consumable", "itempack_mod_6", "", "count"], 2)
        .unwrap();
    PlayerSeed::Json(Arc::new(state.to_bytes()))
}

fn router(package: Arc<Package>) -> ShardRouter {
    let options = ShardOptions {
        package: Some(package),
        ..Default::default()
    };
    ShardRouter::spawn(1, seed(), options).unwrap()
}

async fn sync_data(router: &ShardRouter, ts: i64) -> serde_json::Value {
    let (tx, rx) = tokio::sync::oneshot::channel();
    router
        .handle_for(UID)
        .send(ShardRequest::SyncData {
            uid: UID.to_string(),
            ts,
            accept_gzip: false,
            reply: tx,
        })
        .unwrap();
    let reply: ShardReply = rx.await.unwrap().unwrap();
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn use_item(
    router: &ShardRouter,
    item_id: &str,
    inst_id: Option<&str>,
    count: i64,
) -> ShardResult {
    let (tx, rx) = tokio::sync::oneshot::channel();
    router
        .handle_for(UID)
        .send(ShardRequest::UseItem {
            uid: UID.to_string(),
            now: TS,
            item_id: item_id.to_string(),
            inst_id: inst_id.map(str::to_string),
            count,
            reply: tx,
        })
        .unwrap();
    rx.await.unwrap()
}

#[tokio::test]
async fn use_item_updates_delta_and_invalidates_full_cache() {
    let Some(pkg) = open_pkg() else { return };
    let router = router(pkg);

    let first = sync_data(&router, TS).await;
    assert_eq!(first["user"]["inventory"]["30011"], 10);
    let first_bytes = serde_json::to_vec(&first).unwrap();

    // 材料：扣 3，无产出
    let reply = use_item(&router, "30011", None, 3).await.expect("use material");
    let body: serde_json::Value = serde_json::from_slice(&reply.bytes).unwrap();
    assert_eq!(body["items"].as_array().unwrap().len(), 0);
    assert_eq!(body["playerDataDelta"]["modified"]["inventory"]["30011"], 7);

    // 本次改动已随 useItem 响应下发（读取即清空），随后的 syncStatus 应为空增量
    let (tx, rx) = tokio::sync::oneshot::channel();
    router
        .handle_for(UID)
        .send(ShardRequest::SyncStatus {
            uid: UID.to_string(),
            ts: TS,
            reply: tx,
        })
        .unwrap();
    let status: serde_json::Value =
        serde_json::from_slice(&rx.await.unwrap().unwrap().bytes).unwrap();
    assert!(status["playerDataDelta"]["modified"]
        .as_object()
        .unwrap()
        .is_empty());

    // 全量 syncData 版本已变 → 重新装配，内容反映新状态
    let second = sync_data(&router, TS).await;
    assert_eq!(second["user"]["inventory"]["30011"], 7);
    assert_ne!(serde_json::to_vec(&second).unwrap(), first_bytes);

    // 礼包：内容物按份数发放
    let reply = use_item(&router, "itempack_mod_6", Some(""), 1)
        .await
        .expect("use pack");
    let body: serde_json::Value = serde_json::from_slice(&reply.bytes).unwrap();
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["id"], "mod_unlock_token");
    assert_eq!(items[0]["count"], 12);
    assert_eq!(items[0]["type"], "MATERIAL");

    let third = sync_data(&router, TS).await;
    assert_eq!(third["user"]["inventory"]["mod_unlock_token"], 12);
    assert_eq!(
        third["user"]["consumable"]["itempack_mod_6"][""]["count"],
        1
    );
}

#[tokio::test]
async fn use_item_errors_keep_state_untouched() {
    let Some(pkg) = open_pkg() else { return };
    let router = router(pkg);
    let before = sync_data(&router, TS).await;

    let err = use_item(&router, "30011", None, 99).await.expect_err("余额不足");
    assert_eq!(err.status, 400);
    let body: serde_json::Value = serde_json::from_slice(&err.body).unwrap();
    assert_eq!(body["status"], 1);
    assert_eq!(body["code"], "BAD_REQUEST");
    assert!(body["msg"].as_str().unwrap().contains("物品不足"));

    let err = use_item(&router, "no_such_item", None, 1).await.expect_err("未知物品");
    assert_eq!(err.status, 400);

    let after = sync_data(&router, TS).await;
    assert_eq!(before["user"]["inventory"], after["user"]["inventory"]);
}

/// 同一分片内的另一个 uid 使用同一内容包，状态与缓存互不影响。
#[tokio::test]
async fn other_player_gets_independent_state() {
    let Some(pkg) = open_pkg() else { return };
    let router = router(pkg);
    let first = sync_data(&router, TS).await;
    let _ = use_item(&router, "30011", None, 3).await.expect("use material");

    let other = "2";
    let (tx, rx) = tokio::sync::oneshot::channel();
    router
        .handle_for(other)
        .send(ShardRequest::SyncData {
            uid: other.to_string(),
            ts: TS,
            accept_gzip: false,
            reply: tx,
        })
        .unwrap();
    let second: serde_json::Value =
        serde_json::from_slice(&rx.await.unwrap().unwrap().bytes).unwrap();
    // 种子模板重新加载：对方的 30011 仍是 10，不是 7
    assert_eq!(second["user"]["inventory"]["30011"], 10);
    assert_eq!(second["user"]["consumable"]["itempack_mod_6"][""]["count"], 2);
    assert_eq!(first["user"]["inventory"]["30011"], 10);
}
