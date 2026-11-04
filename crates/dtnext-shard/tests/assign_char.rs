//! /building/assignChar 分片层集成：真实存档上的派驻/清人/训练室/上限/WAL 重放。
//!
//! 真实存档或内容包缺失时跳过（纯代码仓库不依赖玩家存档与 65MB 内容包）。
//! 存档事实（D:\develop\DoctorateTs\data\user\databases\1.json）：
//! - slot_15 MANUFACTURE L3 = [141, 11, 22]（char 11 = char_210_stward，changeScale -55）
//! - slot_3  DORMITORY L5  = [-1, -1, -1, -1, -1]（空宿舍）
//! - slot_25 MANUFACTURE L3 = [249, 198, 295]（进驻上限 3）
//! - slot_13 TRAINING L3  = [129, 253]；rooms.TRAINING.slot_13.trainee = {charInstId:253, state:2}
//! - slot_34 CONTROL L5   = [170, 307, 190, 128, 278]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;

fn real_seed() -> Option<PlayerSeed> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: save not found {}", path.display());
        return None;
    }
    Some(PlayerSeed::Json(Arc::new(std::fs::read(&path).unwrap())))
}

fn open_pkg() -> Option<Arc<Package>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/pkg")
        .join(PKG_HASH);
    if !dir.join("manifest.json").is_file() {
        eprintln!("skip: package not found {}", dir.display());
        return None;
    }
    Some(Arc::new(Package::open(dir).expect("open package")))
}

fn temp_log_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "dtnext-assign-{}-{}-{}",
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
        snapshot_interval_ms: 0,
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

async fn assign(
    router: &ShardRouter,
    uid: &str,
    slot: &str,
    ids: &[i64],
) -> serde_json::Value {
    let owned = uid.to_string();
    let slot = slot.to_string();
    let ids = ids.to_vec();
    let reply = send(router, uid, move |reply| ShardRequest::AssignChar {
        uid: owned,
        now: TS,
        room_slot_id: slot,
        char_inst_ids: ids,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

fn list_at<'a>(json: &'a serde_json::Value, slot: &str) -> &'a serde_json::Value {
    &json["playerDataDelta"]["modified"]["building"]["roomSlots"][slot]["charInstIds"]
}

#[tokio::test]
async fn assign_moves_char_and_reports_path_delta() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    // 把 char 11 从 slot_15 派到空宿舍 slot_3（客户端传完整长度列表）。
    let resp = assign(&router, "alice", "slot_3", &[11, -1, -1, -1, -1]).await;
    assert_eq!(
        resp["playerDataDelta"]["modified"]
            .as_object()
            .unwrap()
            .len(),
        1,
        "只有 building 分区改动"
    );
    assert_eq!(list_at(&resp, "slot_15"), &serde_json::json!([141, -1, 22]));
    assert_eq!(
        list_at(&resp, "slot_3"),
        &serde_json::json!([11, -1, -1, -1, -1])
    );
    assert_eq!(
        resp["playerDataDelta"]["deleted"],
        serde_json::json!({}),
        "delta 必须带 deleted 对象骨架"
    );

    // 全量同步核对最终状态（同值第二次派驻不再产生 delta）。
    let synced = sync_data(&router, "alice").await;
    let slots = &synced["user"]["building"]["roomSlots"];
    assert_eq!(slots["slot_15"]["charInstIds"], serde_json::json!([141, -1, 22]));
    assert_eq!(slots["slot_3"]["charInstIds"], serde_json::json!([11, -1, -1, -1, -1]));
    let again = assign(&router, "alice", "slot_3", &[11, -1, -1, -1, -1]).await;
    assert_eq!(
        again["playerDataDelta"]["modified"],
        serde_json::json!({}),
        "同值派驻应为空 delta"
    );
}

#[tokio::test]
async fn over_capacity_is_rejected_without_touching_state() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    // slot_25 是 L3 制造站（maxStationedNum = 3），派 4 人应被拒绝。
    let resp = assign(&router, "alice", "slot_25", &[11, 22, 33, 44]).await;
    assert_eq!(
        resp["playerDataDelta"]["modified"],
        serde_json::json!({}),
        "超编拒绝：空 delta"
    );
    let synced = sync_data(&router, "alice").await;
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_25"]["charInstIds"],
        serde_json::json!([249, 198, 295]),
        "被拒绝时目标房间不变"
    );
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_15"]["charInstIds"],
        serde_json::json!([141, 11, 22]),
        "被拒绝时不应先把干员从原房间清掉"
    );
}

#[tokio::test]
async fn training_room_assignment_syncs_trainer_and_trainee() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    // 170/307 原本都在控制中枢 slot_34，派到训练室后应从原房间清掉。
    let resp = assign(&router, "alice", "slot_13", &[170, 307]).await;
    assert_eq!(
        list_at(&resp, "slot_13"),
        &serde_json::json!([170, 307])
    );
    assert_eq!(
        list_at(&resp, "slot_34"),
        &serde_json::json!([-1, -1, 190, 128, 278]),
        "同一批干员从原房间清为 -1"
    );

    let synced = sync_data(&router, "alice").await;
    let training = &synced["user"]["building"]["rooms"]["TRAINING"]["slot_13"];
    assert_eq!(training["trainer"]["charInstId"], 170);
    assert_eq!(training["trainer"]["state"], 3);
    assert_eq!(training["trainee"]["charInstId"], 307);
    assert_eq!(training["trainee"]["state"], 3);
    assert_eq!(training["trainee"]["targetSkill"], -1);
    assert_eq!(training["trainee"]["speed"], 1);
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_13"]["charInstIds"],
        serde_json::json!([170, 307])
    );
}

#[tokio::test]
async fn unknown_room_slot_is_empty_delta() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    let resp = assign(&router, "alice", "slot_99", &[11, -1, -1, -1, -1]).await;
    assert_eq!(resp["playerDataDelta"]["modified"], serde_json::json!({}));
    let synced = sync_data(&router, "alice").await;
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_15"]["charInstIds"],
        serde_json::json!([141, 11, 22]),
        "未知槽位不写状态"
    );
}

#[tokio::test]
async fn assign_survives_crash_and_wal_replay() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let dir = temp_log_dir("replay");

    {
        let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&dir));
        let resp = assign(&router, "alice", "slot_3", &[11, -1, -1, -1, -1]).await;
        assert_eq!(
            list_at(&resp, "slot_3"),
            &serde_json::json!([11, -1, -1, -1, -1])
        );
        // drop = 崩溃语义：只关闭/刷新 WAL，不写快照。
    }

    let router = spawn(seed, pkg, Some(&dir));
    let synced = sync_data(&router, "alice").await;
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_3"]["charInstIds"],
        serde_json::json!([11, -1, -1, -1, -1]),
        "WAL 重放后派驻结果仍在"
    );
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_15"]["charInstIds"],
        serde_json::json!([141, -1, 22])
    );
}
