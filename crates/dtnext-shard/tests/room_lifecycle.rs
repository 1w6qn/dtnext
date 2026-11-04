//! /building/upgradeRoom + completeUpgradeRoom + degradeRoom 分片层集成。
//!
//! 真实存档是满配布局、电力余额恰为 0：升级需要先腾出电力（把一间宿舍降级），
//! 否则所有加电操作都会被电力校验拒绝。真实存档或内容包缺失时跳过整个测试。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;
const CARBON_1: &str = "3131";
const CARBON_2: &str = "3132";
const CARBON_3: &str = "3133";

fn load_save() -> Option<serde_json::Value> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: 存档不存在 {}", path.display());
        return None;
    }
    let bytes = std::fs::read(&path).expect("read save");
    Some(serde_json::from_slice(&bytes).expect("parse save"))
}

fn seed_from(save: &serde_json::Value) -> PlayerSeed {
    PlayerSeed::Json(Arc::new(
        serde_json::to_vec(save).expect("encode save"),
    ))
}

fn slot_mut<'a>(save: &'a mut serde_json::Value, slot: &str) -> &'a mut serde_json::Value {
    save.get_mut("building")
        .and_then(|value| value.get_mut("roomSlots"))
        .and_then(|value| value.get_mut(slot))
        .unwrap_or_else(|| panic!("roomSlots.{slot} missing"))
}

fn find_slot(save: &serde_json::Value, room_id: &str) -> String {
    save.get("building")
        .and_then(|value| value.get("roomSlots"))
        .and_then(|value| value.as_object())
        .and_then(|slots| {
            slots.iter().find_map(|(slot, data)| {
                (data.get("roomId").and_then(|id| id.as_str()) == Some(room_id))
                    .then(|| slot.clone())
            })
        })
        .unwrap_or_else(|| panic!("no {room_id} slot in save"))
}

fn set_inventory(save: &mut serde_json::Value, item: &str, count: i64) {
    let inventory = save
        .get_mut("inventory")
        .and_then(|value| value.as_object_mut())
        .expect("inventory object");
    inventory.insert(item.to_string(), serde_json::json!(count));
}

/// 满配电力的存档：把一间 5 级宿舍降到 1 级（-65 → -10，腾出 55 点）。
fn save_with_power_headroom() -> Option<serde_json::Value> {
    let mut save = load_save()?;
    let dormitory = find_slot(&save, "DORMITORY");
    slot_mut(&mut save, &dormitory)["level"] = serde_json::json!(1);
    Some(save)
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
        "dtnext-room-lifecycle-{}-{}-{}",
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

async fn upgrade(router: &ShardRouter, uid: &str, slot: &str, level: i64) -> serde_json::Value {
    let owned = uid.to_string();
    let slot = slot.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::UpgradeRoom {
        uid: owned,
        now: TS,
        room_slot_id: slot,
        target_level: level,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn complete(router: &ShardRouter, uid: &str) -> serde_json::Value {
    let owned = uid.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::CompleteUpgradeRoom {
        uid: owned,
        now: TS,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn degrade(router: &ShardRouter, uid: &str, slot: &str) -> serde_json::Value {
    let owned = uid.to_string();
    let slot = slot.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::DegradeRoom {
        uid: owned,
        now: TS,
        room_slot_id: slot,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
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

fn modified(delta: &serde_json::Value) -> &serde_json::Map<String, serde_json::Value> {
    delta
        .get("playerDataDelta")
        .and_then(|value| value.get("modified"))
        .and_then(|value| value.as_object())
        .expect("playerDataDelta.modified")
}

#[tokio::test]
async fn upgrade_charges_cost_and_starts_construction() {
    let Some(mut save) = save_with_power_headroom() else {
        return;
    };
    // MANUFACTURE 2 级 → 3 级需要 3133 × 5、labor 120；存档里升到 2 级。
    slot_mut(&mut save, "slot_25")["level"] = serde_json::json!(2);
    set_inventory(&mut save, CARBON_3, 5);
    let Some(package) = open_pkg() else {
        return;
    };
    let router = spawn(seed_from(&save), package, None);

    let delta = upgrade(&router, "alice", "slot_25", 3).await;
    let changed = modified(&delta);
    let slot = &changed["building"]["roomSlots"]["slot_25"];
    assert_eq!(slot["level"], serde_json::json!(3));
    assert_eq!(slot["state"], serde_json::json!(1));
    assert!(
        slot.get("completeConstructTime").is_none(),
        "upgradeRoom 不改写 completeConstructTime（与参考实现一致）"
    );
    assert_eq!(changed["inventory"][CARBON_3], serde_json::json!(0));
    assert_eq!(
        changed["building"]["status"]["labor"]["value"],
        serde_json::json!(105)
    );
    assert_eq!(
        changed["building"]["maxLevelReached"]["MANUFACTURE"],
        serde_json::json!(3)
    );

    let user = sync_data(&router, "alice").await;
    let user = &user["user"];
    assert_eq!(user["building"]["roomSlots"]["slot_25"]["level"], serde_json::json!(3));
    assert_eq!(user["building"]["roomSlots"]["slot_25"]["state"], serde_json::json!(1));
    assert_eq!(user["inventory"][CARBON_3], serde_json::json!(0));
    assert_eq!(
        user["building"]["status"]["labor"]["value"],
        serde_json::json!(105)
    );
}

#[tokio::test]
async fn upgrade_at_max_level_is_empty_delta() {
    let Some(mut save) = load_save() else {
        return;
    };
    set_inventory(&mut save, CARBON_3, 5);
    let Some(package) = open_pkg() else {
        return;
    };
    let router = spawn(seed_from(&save), package, None);

    // 真实存档 48 槽满配，slot_25 已经是 MANUFACTURE 3 级（最高级）。
    for target in [3, 9] {
        let delta = upgrade(&router, "alice", "slot_25", target).await;
        assert!(
            modified(&delta).is_empty(),
            "targetLevel={target} 应被拒绝且不改状态"
        );
    }
    let user = sync_data(&router, "alice").await;
    assert_eq!(
        user["user"]["building"]["roomSlots"]["slot_25"]["level"],
        serde_json::json!(3)
    );
}

#[tokio::test]
async fn complete_only_finishes_due_slots_and_refreshes_event() {
    let Some(mut save) = load_save() else {
        return;
    };
    // slot_25 已到点；slot_15 还在建造中（未来），不应被推进。
    slot_mut(&mut save, "slot_25")["state"] = serde_json::json!(1);
    slot_mut(&mut save, "slot_25")["completeConstructTime"] = serde_json::json!(TS - 10);
    slot_mut(&mut save, "slot_15")["state"] = serde_json::json!(1);
    slot_mut(&mut save, "slot_15")["completeConstructTime"] = serde_json::json!(TS + 5_000);
    let Some(package) = open_pkg() else {
        return;
    };
    let router = spawn(seed_from(&save), package, None);

    let delta = complete(&router, "alice").await;
    let changed = modified(&delta);
    let slots = changed["building"]["roomSlots"]
        .as_object()
        .expect("roomSlots delta");
    assert_eq!(slots.len(), 1, "只有到点的槽位进 delta: {slots:?}");
    assert_eq!(slots["slot_25"]["state"], serde_json::json!(2));
    // event.building 无条件刷新到下一个 04:00/16:00 边界。
    let event = &changed["event"]["building"];
    // TS=1_760_000_000 → 本地 16:53:20，下一个边界是次日 04:00（+40,000s）。
    assert_eq!(event, &serde_json::json!(1_760_040_000));

    let user = sync_data(&router, "alice").await;
    let user = &user["user"];
    assert_eq!(user["building"]["roomSlots"]["slot_25"]["state"], serde_json::json!(2));
    assert_eq!(user["building"]["roomSlots"]["slot_15"]["state"], serde_json::json!(1));
}

#[tokio::test]
async fn degrade_lowers_level_and_rejects_protected_or_unpowered() {
    let Some(mut save) = load_save() else {
        return;
    };
    slot_mut(&mut save, "slot_25")["level"] = serde_json::json!(2);
    let Some(package) = open_pkg() else {
        return;
    };
    let router = spawn(seed_from(&save), package, None);

    let delta = degrade(&router, "alice", "slot_25").await;
    let changed = modified(&delta);
    let slot = &changed["building"]["roomSlots"]["slot_25"];
    assert_eq!(slot["level"], serde_json::json!(1));
    // state 本来就是 2，同值写入不进 delta（只有 level 变化）。
    assert!(slot.get("state").is_none());
    assert!(changed.get("inventory").is_none(), "降级不返还材料");

    // CONTROL（canLevelDown 缺失 = false）不可降级。
    let delta = degrade(&router, "alice", "slot_34").await;
    assert!(modified(&delta).is_empty(), "CONTROL 不可降级");

    // POWER 降级会减少供电，满配余额 0 → 电力校验拒绝。
    let power = find_slot(&save, "POWER");
    let delta = degrade(&router, "alice", &power).await;
    assert!(modified(&delta).is_empty(), "POWER 降级会供电不足");

    let user = sync_data(&router, "alice").await;
    assert_eq!(
        user["user"]["building"]["roomSlots"]["slot_25"]["level"],
        serde_json::json!(1)
    );
    assert_eq!(user["user"]["building"]["roomSlots"]["slot_25"]["state"], serde_json::json!(2));
    assert_eq!(
        user["user"]["building"]["roomSlots"]["slot_34"]["level"],
        serde_json::json!(5)
    );
}

#[tokio::test]
async fn lifecycle_operations_survive_crash_and_wal_replay() {
    let Some(mut save) = save_with_power_headroom() else {
        return;
    };
    slot_mut(&mut save, "slot_25")["level"] = serde_json::json!(2);
    set_inventory(&mut save, CARBON_3, 5);
    let Some(package) = open_pkg() else {
        return;
    };
    let log_dir = temp_log_dir("wal");
    {
        let router = spawn(seed_from(&save), Arc::clone(&package), Some(&log_dir));
        upgrade(&router, "alice", "slot_25", 3).await;
        complete(&router, "alice").await;
        degrade(&router, "alice", "slot_34").await;
        // drop = 崩溃语义（只 flush/关 WAL，不写快照）
    }
    let router = spawn(seed_from(&save), package, Some(&log_dir));
    let user = sync_data(&router, "alice").await;
    let user = &user["user"];
    assert_eq!(user["building"]["roomSlots"]["slot_25"]["level"], serde_json::json!(3));
    assert_eq!(user["building"]["roomSlots"]["slot_25"]["state"], serde_json::json!(2));
    assert_eq!(user["inventory"][CARBON_3], serde_json::json!(0));
    assert_eq!(
        user["building"]["status"]["labor"]["value"],
        serde_json::json!(105)
    );
    let _ = std::fs::remove_dir_all(&log_dir);
}
