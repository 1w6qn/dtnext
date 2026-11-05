//! /building/setPrivateDormOwner + /building/cleanRoomSlot 分片层集成：真实存档上的
//! 私人宿舍迁移、清空宿舍（含心情档位重算）、空增量与 WAL 崩溃重放。
//!
//! 真实存档或内容包缺失时跳过（纯代码仓库不依赖玩家存档与 65MB 内容包）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;

fn real_save() -> Option<Arc<Vec<u8>>> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: 存档不存在 {}", path.display());
        return None;
    }
    Some(Arc::new(std::fs::read(&path).expect("read save")))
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
        "dtnext-housing-{}-{}-{}",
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

async fn send<F>(router: &ShardRouter, uid: &str, make: F) -> ShardResult
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for(uid).send(make(tx)).unwrap();
    rx.await.unwrap()
}

async fn set_owner(router: &ShardRouter, uid: &str, slot: &str, inst: Option<i64>) -> ShardResult {
    let owned = uid.to_string();
    let slot = slot.to_string();
    send(router, uid, move |reply| ShardRequest::SetPrivateDormOwner {
        uid: owned,
        now: TS,
        slot_id: slot,
        char_inst_id: inst,
        reply,
    })
    .await
}

async fn clean(router: &ShardRouter, uid: &str, slot: &str) -> ShardResult {
    let owned = uid.to_string();
    let slot = slot.to_string();
    send(router, uid, move |reply| ShardRequest::CleanRoomSlot {
        uid: owned,
        now: TS,
        room_slot_id: slot,
        reply,
    })
    .await
}

async fn sync_data(router: &ShardRouter, uid: &str) -> serde_json::Value {
    let owned = uid.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::SyncData {
        uid: owned,
        ts: TS,
        accept_gzip: false,
        reply,
    })
    .await
    .expect("syncData ok");
    serde_json::from_slice(&reply.bytes).unwrap()
}

fn ok(reply: ShardReply) -> serde_json::Value {
    serde_json::from_slice(&reply.bytes).expect("json body")
}

fn modified(body: &serde_json::Value) -> &serde_json::Value {
    body.pointer("/playerDataDelta/modified").expect("modified")
}

#[tokio::test]
async fn set_private_dorm_owner_migrates_owner_in_delta() {
    let (Some(save), Some(package)) = (real_save(), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let body = ok(set_owner(&router, "alice", "slot_47", Some(81))
        .await
        .expect("setPrivateDormOwner ok"));
    let delta = modified(&body);
    assert_eq!(
        delta.pointer("/building/rooms/PRIVATE/slot_47/owners"),
        Some(&serde_json::json!([81]))
    );
    assert_eq!(
        delta.pointer("/building/rooms/PRIVATE/slot_41/owners"),
        Some(&serde_json::json!([]))
    );
    assert_eq!(
        delta.pointer("/building/chars/1/privateRooms"),
        Some(&serde_json::json!([]))
    );
    assert_eq!(
        delta.pointer("/building/chars/81/privateRooms"),
        Some(&serde_json::json!(["slot_47"]))
    );
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/rooms/PRIVATE/slot_47/owners"),
        Some(&serde_json::json!([81]))
    );
}

#[tokio::test]
async fn set_private_dorm_owner_unknown_room_returns_empty_delta() {
    let (Some(save), Some(package)) = (real_save(), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let body = ok(set_owner(&router, "alice", "slot_999", Some(81))
        .await
        .expect("setPrivateDormOwner ok"));
    assert_eq!(modified(&body), &serde_json::json!({}));
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/rooms/PRIVATE/slot_47/owners"),
        Some(&serde_json::json!([1]))
    );
}

#[tokio::test]
async fn clean_room_slot_clears_dorm_and_recomputes_scales_in_delta() {
    let (Some(save), Some(package)) = (real_save(), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let body = ok(clean(&router, "alice", "slot_28").await.expect("cleanRoomSlot ok"));
    let delta = modified(&body);
    assert_eq!(
        delta.pointer("/building/roomSlots/slot_28/charInstIds"),
        Some(&serde_json::json!([-1, -1, -1, -1, -1]))
    );
    assert_eq!(
        delta.pointer("/building/chars/27/changeScale"),
        Some(&serde_json::json!(0))
    );
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/roomSlots/slot_28/charInstIds"),
        Some(&serde_json::json!([-1, -1, -1, -1, -1]))
    );
}

#[tokio::test]
async fn clean_room_slot_unknown_room_returns_empty_delta() {
    let (Some(save), Some(package)) = (real_save(), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let body = ok(clean(&router, "alice", "slot_999").await.expect("cleanRoomSlot ok"));
    assert_eq!(modified(&body), &serde_json::json!({}));
}

#[tokio::test]
async fn housing_changes_survive_crash_and_wal_replay() {
    let (Some(save), Some(package)) = (real_save(), open_pkg()) else {
        return;
    };
    let log_dir = temp_log_dir("replay");
    let seed = PlayerSeed::Json(Arc::clone(&save));
    {
        let router = spawn(seed.clone(), Arc::clone(&package), Some(&log_dir));
        ok(set_owner(&router, "alice", "slot_47", Some(81))
            .await
            .expect("setPrivateDormOwner ok"));
        ok(clean(&router, "alice", "slot_28").await.expect("cleanRoomSlot ok"));
        // 不调用 router.shutdown()：Drop 只 flush/关 WAL，等价 kill -9。
    }
    let router = spawn(seed, package, Some(&log_dir));
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/rooms/PRIVATE/slot_47/owners"),
        Some(&serde_json::json!([81]))
    );
    assert_eq!(
        state.pointer("/user/building/chars/1/privateRooms"),
        Some(&serde_json::json!([]))
    );
    assert_eq!(
        state.pointer("/user/building/roomSlots/slot_28/charInstIds"),
        Some(&serde_json::json!([-1, -1, -1, -1, -1]))
    );
}
