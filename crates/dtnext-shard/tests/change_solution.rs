//! /building/changeManufactureSolution 分片层集成：结算已产出 → 切配方 → delta、no-op、WAL 重放。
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
/// 真实存档 inventory.3003 的初始数量。
const INV_3003: i64 = 2140;
/// slot_25 切换前的累计产出（存档 26 + 生产到 TS 的 73）。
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
        "dtnext-change-solution-{}-{}-{}",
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

async fn change(
    router: &ShardRouter,
    uid: &str,
    slot: &str,
    formula: &str,
    count: i64,
) -> serde_json::Value {
    let owned = uid.to_string();
    let slot = slot.to_string();
    let formula = formula.to_string();
    let reply = send(router, uid, move |reply| {
        ShardRequest::ChangeManufactureSolution {
            uid: owned,
            now: TS,
            room_slot_id: slot,
            target_formula_id: formula,
            solution_count: count,
            reply,
        }
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

fn user_of(sync: &serde_json::Value) -> &serde_json::Value {
    sync.get("user").expect("syncData carries user")
}

fn manufacture_slot<'a>(json: &'a serde_json::Value, slot: &str) -> &'a serde_json::Value {
    &json["building"]["rooms"]["MANUFACTURE"][slot]
}

fn inv_count(user: &serde_json::Value, item: &str) -> i64 {
    user["inventory"][item].as_i64().unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn change_settles_current_formula_and_switches() {
    let (Some(seed), Some(package)) = (real_seed(), open_pkg()) else {
        return;
    };
    let router = spawn(seed, package, None);
    let body = change(&router, "1", "slot_25", "1", 40).await;
    assert_eq!(body["change"], serde_json::json!(false));
    let modified = &body["playerDataDelta"]["modified"];
    assert!(modified.get("building").is_some(), "building 分区进 delta: {modified}");
    assert!(modified.get("inventory").is_some(), "结算改动 inventory 进 delta: {modified}");

    let sync = sync_data(&router, "1").await;
    let user = user_of(&sync);
    let slot = manufacture_slot(user, "slot_25");
    assert_eq!(slot["formulaId"], serde_json::json!("1"));
    assert_eq!(slot["state"], serde_json::json!(1));
    assert_eq!(slot["remainSolutionCnt"], serde_json::json!(40));
    assert_eq!(slot["outputSolutionCnt"], serde_json::json!(0));
    assert_eq!(slot["processPoint"].as_f64(), Some(0.0));
    assert_eq!(slot["completeWorkTime"], serde_json::json!(-1));
    assert_eq!(slot["lastUpdateTime"], serde_json::json!(TS));
    // 旧配方（4 号 → 3003）的 99 份产出已入包。
    assert_eq!(inv_count(user, "3003"), INV_3003 + HARVEST);
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switching_to_the_same_formula_accrues_and_resets() {
    let (Some(seed), Some(package)) = (real_seed(), open_pkg()) else {
        return;
    };
    let router = spawn(seed, package, None);
    // 目标仍是 4 号配方：仍然先结算再重置（对齐参考实现：不做同配方特判）。
    let body = change(&router, "1", "slot_25", "4", 99).await;
    assert_eq!(body["change"], serde_json::json!(false));
    let sync = sync_data(&router, "1").await;
    let user = user_of(&sync);
    let slot = manufacture_slot(user, "slot_25");
    assert_eq!(slot["formulaId"], serde_json::json!("4"));
    assert_eq!(slot["remainSolutionCnt"], serde_json::json!(99));
    assert_eq!(slot["outputSolutionCnt"], serde_json::json!(0));
    assert_eq!(inv_count(user, "3003"), INV_3003 + HARVEST);
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_room_and_unknown_formula_are_noops() {
    let (Some(seed), Some(package)) = (real_seed(), open_pkg()) else {
        return;
    };
    let router = spawn(seed, package, None);
    let body = change(&router, "1", "slot_99", "1", 10).await;
    assert_eq!(body["change"], serde_json::json!(false));
    let modified = &body["playerDataDelta"]["modified"];
    assert_eq!(modified.as_object().map(|map| map.len()), Some(0), "未知房间空 delta: {modified}");

    let body = change(&router, "1", "slot_25", "no-such-formula", 10).await;
    assert_eq!(body["change"], serde_json::json!(false));
    let modified = &body["playerDataDelta"]["modified"];
    assert_eq!(modified.as_object().map(|map| map.len()), Some(0), "未知配方空 delta: {modified}");

    // 未解锁/未知配方不能顺手结算：产出与剩余计划都原样保留。
    let sync = sync_data(&router, "1").await;
    let user = user_of(&sync);
    let slot = manufacture_slot(user, "slot_25");
    assert_eq!(slot["formulaId"], serde_json::json!("4"));
    assert_eq!(slot["outputSolutionCnt"], serde_json::json!(26));
    assert_eq!(slot["remainSolutionCnt"], serde_json::json!(73));
    assert_eq!(inv_count(user, "3003"), INV_3003);
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn change_survives_crash_and_wal_replay() {
    let (Some(seed), Some(package)) = (real_seed(), open_pkg()) else {
        return;
    };
    let log_dir = temp_log_dir("replay");
    let expected = {
        let router = spawn(seed.clone(), package.clone(), Some(&log_dir));
        let body = change(&router, "1", "slot_25", "1", 40).await;
        assert_eq!(body["change"], serde_json::json!(false));
        let sync = sync_data(&router, "1").await;
        let user = user_of(&sync);
        let slot = manufacture_slot(user, "slot_25");
        let expected = (
            slot["formulaId"].clone(),
            slot["remainSolutionCnt"].clone(),
            inv_count(user, "3003"),
        );
        drop(router); // Drop = 崩溃语义：只 flush/关 WAL，不写快照。
        expected
    };
    let router = spawn(seed, package, Some(&log_dir));
    let sync = sync_data(&router, "1").await;
    let user = user_of(&sync);
    let slot = manufacture_slot(user, "slot_25");
    assert_eq!(
        (slot["formulaId"].clone(), slot["remainSolutionCnt"].clone(), inv_count(user, "3003")),
        expected
    );
    router.shutdown();
    let _ = std::fs::remove_dir_all(&log_dir);
}
