//! /building/settleManufacture 分片层集成：真实存档结算 → delta、supplement 语义、WAL 重放。
//!
//! 真实存档或内容包缺失时跳过（纯代码仓库不依赖玩家存档与 65MB 内容包）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

/// 真实存档路径（本机存在才跑）。
const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
/// 内容包目录名（与 scripts/smoke*.ps1 一致）。
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
/// 晚于存档里所有 lastUpdateTime / completeWorkTime（存档时间戳在 2025-01）。
const TS: i64 = 1_760_000_000;
/// 真实存档 inventory.3003 的初始数量（结算前）。
const INV_3003: i64 = 2140;
/// slot_25 结算时的总产出：存档已积累 26 份 + 生产到 TS 的 73 份。
const HARVEST: i64 = 99;

fn real_seed() -> Option<PlayerSeed> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: 存档不存在 {}", path.display());
        return None;
    }
    let bytes = std::fs::read(&path).expect("read save");
    Some(PlayerSeed::Json(Arc::new(bytes)))
}

fn open_pkg() -> Option<Arc<Package>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/pkg")
        .join(PKG_HASH);
    if !dir.join("manifest.json").is_file() {
        eprintln!("skip: 内容包不存在 {}", dir.display());
        return None;
    }
    Some(Arc::new(Package::open(dir).expect("open package")))
}

fn temp_log_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "dtnext-settle-{}-{}-{}",
        name,
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn spawn(seed: PlayerSeed, package: Arc<Package>, log_dir: Option<&Path>) -> ShardRouter {
    let options = ShardOptions {
        log_dir: log_dir.map(Path::to_path_buf),
        package: Some(package),
        ..ShardOptions::default()
    };
    ShardRouter::spawn(1, seed, options).unwrap()
}

async fn send<F>(router: &ShardRouter, uid: &str, make: F) -> ShardReply
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for(uid).send(make(tx)).unwrap();
    rx.await.unwrap().unwrap()
}

async fn sync_data(router: &ShardRouter, uid: &str) -> serde_json::Value {
    let owned = uid.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::SyncData {
        uid: owned,
        ts: TS,
        accept_gzip: false,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn building_sync(router: &ShardRouter, uid: &str) -> serde_json::Value {
    let owned = uid.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::BuildingSync {
        uid: owned,
        ts: TS,
        accept_gzip: false,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn settle(
    router: &ShardRouter,
    uid: &str,
    slots: &[&str],
    supplement: i64,
) -> serde_json::Value {
    let owned = uid.to_string();
    let slots: Vec<String> = slots.iter().map(|slot| slot.to_string()).collect();
    let reply = send(router, uid, move |reply| ShardRequest::SettleManufacture {
        uid: owned,
        now: TS,
        room_slot_ids: slots,
        supplement,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

fn manufacture_slot<'a>(json: &'a serde_json::Value, slot: &str) -> &'a serde_json::Value {
    &json["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"][slot]
}

#[tokio::test]
async fn settle_stops_room_and_pays_out() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    let before = building_sync(&router, "alice").await;
    assert_eq!(
        before["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"]["slot_25"]
            ["outputSolutionCnt"],
        HARVEST,
        "sync 到 TS 后应累计到 26+73 份"
    );

    // supplement=0：免费配方也不补货，结算后停止房间。
    let resp = settle(&router, "alice", &["slot_25"], 0).await;
    assert_eq!(resp["supplement"], 1, "supplement = 结算房间数");
    // delta 只带真正变化的路径：state/formulaId/output/processPoint。
    let slot = manufacture_slot(&resp, "slot_25");
    assert_eq!(slot["state"], 0, "计划耗尽且不补货应停止");
    assert_eq!(slot["formulaId"], "");
    assert_eq!(slot["outputSolutionCnt"], 0);
    assert_eq!(slot["processPoint"].as_f64(), Some(0.0));
    assert_eq!(
        resp["playerDataDelta"]["modified"]["inventory"]["3003"],
        INV_3003 + HARVEST,
        "免费配方 4 → 3003 × 99 入包"
    );

    // 未变化的字段不在 delta 里，从全量 syncData 校验最终状态与持久化。
    let synced = sync_data(&router, "alice").await;
    assert_eq!(synced["user"]["inventory"]["3003"], INV_3003 + HARVEST);
    let room = &synced["user"]["building"]["rooms"]["MANUFACTURE"]["slot_25"];
    assert_eq!(room["state"], 0);
    assert_eq!(room["formulaId"], "");
    assert_eq!(room["remainSolutionCnt"], 0);
    assert_eq!(room["outputSolutionCnt"], 0);
    assert_eq!(room["processPoint"].as_f64(), Some(0.0));
    assert_eq!(room["completeWorkTime"], -1);
    assert_eq!(room["lastUpdateTime"], TS);
}

#[tokio::test]
async fn settle_with_supplement_refills_free_recipe() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    let _ = building_sync(&router, "carol").await;
    let resp = settle(&router, "carol", &["slot_5"], 1).await;
    assert_eq!(resp["supplement"], 1);
    // delta 只带变化路径：remainSolutionCnt / outputSolutionCnt / processPoint。
    let slot = manufacture_slot(&resp, "slot_5");
    assert_eq!(slot["remainSolutionCnt"], HARVEST, "回填 remain=min(99, harvest)=99");
    assert_eq!(slot["outputSolutionCnt"], 0);
    assert_eq!(slot["processPoint"].as_f64(), Some(0.0));
    assert_eq!(
        resp["playerDataDelta"]["modified"]["inventory"]["3003"],
        INV_3003 + HARVEST
    );

    // state/formulaId 未变化（不在 delta 里），从全量 syncData 校验仍在生产。
    let synced = sync_data(&router, "carol").await;
    let room = &synced["user"]["building"]["rooms"]["MANUFACTURE"]["slot_5"];
    assert_eq!(room["state"], 1, "免费配方 + supplement>0 应继续生产");
    assert_eq!(room["formulaId"], "4");
    assert_eq!(room["remainSolutionCnt"], HARVEST);
    assert_eq!(room["outputSolutionCnt"], 0);
    assert_eq!(room["processPoint"].as_f64(), Some(0.0));
    assert_eq!(room["completeWorkTime"], -1);
}

#[tokio::test]
async fn settle_is_isolated_between_players() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    let _ = building_sync(&router, "alice").await;
    let _ = settle(&router, "alice", &["slot_25"], 0).await;

    // bob 的 building 不受 alice 结算影响：仍是 state=1、output=99、remain=0。
    let bob_building = building_sync(&router, "bob").await;
    let bob_slot = &bob_building["playerDataDelta"]["modified"]["building"]["rooms"]
        ["MANUFACTURE"]["slot_25"];
    assert_eq!(bob_slot["state"], 1);
    assert_eq!(bob_slot["outputSolutionCnt"], HARVEST);
    let bob = sync_data(&router, "bob").await;
    assert_eq!(bob["user"]["inventory"]["3003"], INV_3003);
}

#[tokio::test]
async fn settle_survives_crash_and_wal_replay() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let dir = temp_log_dir("settle-replay");

    {
        let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&dir));
        let _ = building_sync(&router, "alice").await;
        let resp = settle(&router, "alice", &["slot_25"], 0).await;
        assert_eq!(resp["supplement"], 1);
        // drop = 崩溃语义：只关闭/刷新 WAL，不写快照。
    }

    let router = spawn(seed, pkg, Some(&dir));
    let synced = sync_data(&router, "alice").await;
    assert_eq!(
        synced["user"]["inventory"]["3003"],
        INV_3003 + HARVEST,
        "WAL 重放应恢复结算后的库存"
    );
    assert_eq!(
        synced["user"]["building"]["rooms"]["MANUFACTURE"]["slot_25"]["state"],
        0,
        "WAL 重放应恢复停止的房间"
    );
    // 后续 sync 不应把已停止的制造站重新拉起。
    let after = building_sync(&router, "alice").await;
    let slot = &after["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"]["slot_25"];
    assert_eq!(slot["state"], 0);
    assert_eq!(slot["formulaId"], "");
}
