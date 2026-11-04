//! /building/buildRoom 分片层集成：成本/电力拒绝、同房间重建、WAL 崩溃重放。
//!
//! 真实存档或内容包缺失时跳过（纯代码仓库不依赖玩家存档与 65MB 内容包）。
//!
//! 真实存档是满配布局（48 槽全建、电力余额恰为 0、material 3131 = 0）：
//! - 不补材料时任何建造都被成本校验拒绝；
//! - 补材料后「在同槽位重建同类型房间」电力不变 → 可以建造成功（参考实现的允许行为）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;
/// 建造材料（碳）的 ItemId；MANUFACTURE 1 级相位需要 1 个。
const CARBON: &str = "3131";

fn load_save() -> Option<Vec<u8>> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: 存档不存在 {}", path.display());
        return None;
    }
    Some(std::fs::read(&path).expect("read save"))
}

/// 真实存档 + 补 N 个建造材料（返回抢占前的 JSON 字节）。
fn seeded_with_carbon(count: i64) -> Option<PlayerSeed> {
    let bytes = load_save()?;
    let mut save: serde_json::Value = serde_json::from_slice(&bytes).expect("parse save");
    let inventory = save
        .get_mut("inventory")
        .and_then(|value| value.as_object_mut())
        .expect("inventory object");
    inventory.insert(CARBON.to_string(), serde_json::json!(count));
    Some(PlayerSeed::Json(Arc::new(
        serde_json::to_vec(&save).expect("encode save"),
    )))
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
        "dtnext-build-room-{}-{}-{}",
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

async fn build(router: &ShardRouter, uid: &str, slot: &str, room: &str) -> serde_json::Value {
    let owned = uid.to_string();
    let slot = slot.to_string();
    let room = room.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::BuildRoom {
        uid: owned,
        now: TS,
        room_slot_id: slot,
        room_id: room,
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

fn modified(body: &serde_json::Value) -> &serde_json::Value {
    body.pointer("/playerDataDelta/modified").expect("modified")
}

#[tokio::test]
async fn build_without_materials_is_rejected_with_empty_delta() {
    let (Some(seed), Some(package)) = (load_save().map(|b| PlayerSeed::Json(Arc::new(b))), open_pkg())
    else {
        return;
    };
    let router = spawn(seed, Arc::clone(&package), None);
    let body = build(&router, "alice", "slot_25", "MANUFACTURE").await;
    assert_eq!(
        modified(&body).as_object().map(|m| m.len()),
        Some(0),
        "拒绝时返回空 delta: {body}"
    );
    let user = sync_data(&router, "alice").await["user"].clone();
    assert_eq!(
        user.pointer("/building/roomSlots/slot_25/state")
            .and_then(|v| v.as_i64()),
        Some(2),
        "拒绝后槽位保持已建成状态"
    );
    router.shutdown();
}

#[tokio::test]
async fn rebuilding_same_room_charges_cost_and_sets_timer() {
    let (Some(seed), Some(package)) = (seeded_with_carbon(5), open_pkg()) else {
        return;
    };
    let router = spawn(seed, package, None);
    let body = build(&router, "alice", "slot_25", "MANUFACTURE").await;
    let modified = modified(&body);
    assert_eq!(
        modified
            .pointer("/building/roomSlots/slot_25/state")
            .and_then(|v| v.as_i64()),
        Some(1)
    );
    assert_eq!(
        modified
            .pointer("/building/roomSlots/slot_25/completeConstructTime")
            .and_then(|v| v.as_i64()),
        Some(TS + 1)
    );
    assert_eq!(
        modified.pointer("/inventory/3131").and_then(|v| v.as_i64()),
        Some(4)
    );
    assert_eq!(
        modified
            .pointer("/building/status/labor/value")
            .and_then(|v| v.as_i64()),
        Some(215)
    );
    assert_eq!(
        modified
            .pointer("/building/maxLevelReached/MANUFACTURE")
            .and_then(|v| v.as_i64()),
        Some(1)
    );

    let user = sync_data(&router, "alice").await["user"].clone();
    assert_eq!(
        user.pointer("/building/roomSlots/slot_25/state")
            .and_then(|v| v.as_i64()),
        Some(1)
    );
    assert_eq!(
        user.pointer("/building/roomSlots/slot_25/completeConstructTime")
            .and_then(|v| v.as_i64()),
        Some(TS + 1)
    );
    assert_eq!(
        user.pointer("/inventory/3131").and_then(|v| v.as_i64()),
        Some(4)
    );
    assert_eq!(
        user.pointer("/building/status/labor/value")
            .and_then(|v| v.as_i64()),
        Some(215)
    );
    assert_eq!(
        user.pointer("/building/rooms/MANUFACTURE/slot_25/state")
            .and_then(|v| v.as_i64()),
        Some(1),
        "既有房间对象的 state 是生产状态，建造流程不改写它（参考实现只在缺失时补 state=1）"
    );
    router.shutdown();
}

#[tokio::test]
async fn build_with_power_shortage_is_rejected_with_empty_delta() {
    let (Some(seed), Some(package)) = (seeded_with_carbon(5), open_pkg()) else {
        return;
    };
    let router = spawn(seed, package, None);
    // slot_37 是电梯（相位电量 0），满配布局电力余额恰为 0 → 建 -10 的房间必然缺电。
    let body = build(&router, "alice", "slot_37", "DORMITORY").await;
    assert_eq!(
        modified(&body).as_object().map(|m| m.len()),
        Some(0),
        "电力不足时返回空 delta: {body}"
    );
    let user = sync_data(&router, "alice").await["user"].clone();
    assert_eq!(
        user.pointer("/building/roomSlots/slot_37/roomId")
            .and_then(|v| v.as_str()),
        Some("ELEVATOR")
    );
    assert_eq!(
        user.pointer("/inventory/3131").and_then(|v| v.as_i64()),
        Some(5),
        "拒绝不扣材料"
    );
    router.shutdown();
}

#[tokio::test]
async fn build_unknown_slot_is_empty_delta() {
    let (Some(seed), Some(package)) = (seeded_with_carbon(5), open_pkg()) else {
        return;
    };
    let router = spawn(seed, package, None);
    let body = build(&router, "alice", "slot_99", "MANUFACTURE").await;
    assert_eq!(modified(&body).as_object().map(|m| m.len()), Some(0));
    router.shutdown();
}

#[tokio::test]
async fn build_survives_crash_and_wal_replay() {
    let (Some(seed), Some(package)) = (seeded_with_carbon(5), open_pkg()) else {
        return;
    };
    let log_dir = temp_log_dir("replay");
    let router = spawn(seed, Arc::clone(&package), Some(&log_dir));
    let body = build(&router, "alice", "slot_25", "MANUFACTURE").await;
    assert_eq!(
        modified(&body)
            .pointer("/building/roomSlots/slot_25/state")
            .and_then(|v| v.as_i64()),
        Some(1)
    );
    // drop = 崩溃语义（只 flush/关 WAL，不写快照）。
    drop(router);

    let router = spawn(seeded_with_carbon(5).unwrap(), package, Some(&log_dir));
    let user = sync_data(&router, "alice").await["user"].clone();
    assert_eq!(
        user.pointer("/building/roomSlots/slot_25/state")
            .and_then(|v| v.as_i64()),
        Some(1),
        "WAL 重放后仍处于建造中"
    );
    assert_eq!(
        user.pointer("/building/roomSlots/slot_25/completeConstructTime")
            .and_then(|v| v.as_i64()),
        Some(TS + 1)
    );
    assert_eq!(
        user.pointer("/inventory/3131").and_then(|v| v.as_i64()),
        Some(4),
        "重放不会再扣一次材料"
    );
    assert_eq!(
        user.pointer("/building/status/labor/value")
            .and_then(|v| v.as_i64()),
        Some(215)
    );
    router.shutdown();
    let _ = std::fs::remove_dir_all(&log_dir);
}
