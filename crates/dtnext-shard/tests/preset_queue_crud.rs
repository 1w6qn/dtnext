//! /building/addPresetQueue、deletePresetQueue、editPresetQueue 分片层集成：
//! 真实存档上的预设队列增删改 / 同值不标脏 / WAL 重放。
//!
//! 真实存档事实（D:\develop\DoctorateTs\data\user\databases\1.json）：
//! - slot_34 CONTROL 当前排班 [170,307,190,128,278]，预设队列唯一一组 [170,190,128,278,307]
//! - slot_36 MEETING 预设队列 [[213,160],[197,253]]
//! - slot_99 不存在；房间对象缺失的槽位（未建造）也应当 no-op。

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
        "dtnext-preset-crud-{}-{}-{}",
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

async fn add(router: &ShardRouter, uid: &str, slot: &str, list: Option<Vec<i64>>) -> serde_json::Value {
    let owned = uid.to_string();
    let slot_id = slot.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::AddPresetQueue {
        uid: owned,
        now: TS,
        room_slot_id: slot_id,
        char_inst_ids: list,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn delete(router: &ShardRouter, uid: &str, slot: &str, index: Option<i64>) -> serde_json::Value {
    let owned = uid.to_string();
    let slot_id = slot.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::DeletePresetQueue {
        uid: owned,
        now: TS,
        room_slot_id: slot_id,
        index,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn edit(
    router: &ShardRouter,
    uid: &str,
    slot: &str,
    index: Option<i64>,
    queue: Option<Vec<i64>>,
) -> serde_json::Value {
    let owned = uid.to_string();
    let slot_id = slot.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::EditPresetQueue {
        uid: owned,
        now: TS,
        room_slot_id: slot_id,
        index,
        queue,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

fn queue_of(sync: &serde_json::Value, room_type: &str, slot: &str) -> Vec<Vec<i64>> {
    sync["user"]["building"]["rooms"][room_type][slot]["presetQueue"]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .map(|group| {
                    group
                        .as_array()
                        .map(|ids| ids.iter().filter_map(serde_json::Value::as_i64).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn modified(delta: &serde_json::Value) -> &serde_json::Value {
    &delta["playerDataDelta"]["modified"]
}

#[tokio::test]
async fn add_appends_current_assignment_and_persists() {
    let Some(seed) = real_seed() else { return };
    let Some(package) = open_pkg() else { return };
    let router = spawn(seed, package, None);

    let delta = add(&router, "alice", "slot_34", None).await;
    let groups = modified(&delta)["building"]["rooms"]["CONTROL"]["slot_34"]["presetQueue"]
        .as_array()
        .expect("presetQueue in delta");
    assert_eq!(groups.len(), 2);
    // 第二组 = 当前排班（add 未带列表时取 roomSlots[slot].charInstIds）
    let added: Vec<i64> = groups[1]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_i64)
        .collect();
    assert_eq!(added, vec![170, 307, 190, 128, 278]);

    let sync = sync_data(&router, "alice").await;
    assert_eq!(
        queue_of(&sync, "CONTROL", "slot_34"),
        vec![vec![170, 190, 128, 278, 307], vec![170, 307, 190, 128, 278]]
    );
}

#[tokio::test]
async fn delete_and_edit_respect_index_and_out_of_range_is_noop() {
    let Some(seed) = real_seed() else { return };
    let Some(package) = open_pkg() else { return };
    let router = spawn(seed, package, None);

    // slot_36 有两组：删除下标 1（含训练位干员 253 的那组）
    let delta = delete(&router, "alice", "slot_36", Some(1)).await;
    assert!(modified(&delta)["building"]["rooms"]["MEETING"]["slot_36"]["presetQueue"].is_array());
    let sync = sync_data(&router, "alice").await;
    assert_eq!(queue_of(&sync, "MEETING", "slot_36"), vec![vec![213, 160]]);

    // 编辑下标 0 为新的干员组
    let delta = edit(&router, "alice", "slot_36", Some(0), Some(vec![197, 253])).await;
    assert!(modified(&delta)["building"]["rooms"]["MEETING"]["slot_36"]["presetQueue"].is_array());
    let sync = sync_data(&router, "alice").await;
    assert_eq!(queue_of(&sync, "MEETING", "slot_36"), vec![vec![197, 253]]);

    // 越界/未知槽位/缺 queue 都是空 delta
    let delta = delete(&router, "alice", "slot_36", Some(9)).await;
    assert!(modified(&delta).as_object().unwrap().is_empty());
    let delta = edit(&router, "alice", "slot_36", Some(5), Some(vec![1, 2])).await;
    assert!(modified(&delta).as_object().unwrap().is_empty());
    let delta = edit(&router, "alice", "slot_36", Some(0), None).await;
    assert!(modified(&delta).as_object().unwrap().is_empty());
    let delta = add(&router, "alice", "slot_99", None).await;
    assert!(modified(&delta).as_object().unwrap().is_empty());
}

#[tokio::test]
async fn same_edit_is_byte_identical_noop() {
    let Some(seed) = real_seed() else { return };
    let Some(package) = open_pkg() else { return };
    let router = spawn(seed, package, None);

    let sync = sync_data(&router, "alice").await;
    assert_eq!(
        queue_of(&sync, "CONTROL", "slot_34"),
        vec![vec![170, 190, 128, 278, 307]]
    );
    let delta = edit(
        &router,
        "alice",
        "slot_34",
        Some(0),
        Some(vec![170, 190, 128, 278, 307]),
    )
    .await;
    assert!(modified(&delta).as_object().unwrap().is_empty());
}

#[tokio::test]
async fn preset_crud_survives_crash_and_wal_replay() {
    let Some(seed) = real_seed() else { return };
    let Some(package) = open_pkg() else { return };
    let log_dir = temp_log_dir("wal");
    {
        let router = spawn(seed, package.clone(), Some(&log_dir));
        add(&router, "alice", "slot_34", Some(vec![11, 22, -1, -1, -1])).await;
        edit(&router, "alice", "slot_34", Some(0), Some(vec![7, 8, -1, -1, -1])).await;
        // Drop = 崩溃语义（只 flush/关 WAL，不写快照）
    }
    let Some(seed) = real_seed() else { return };
    let router = spawn(seed, package, Some(&log_dir));
    let sync = sync_data(&router, "alice").await;
    assert_eq!(
        queue_of(&sync, "CONTROL", "slot_34"),
        vec![vec![7, 8, -1, -1, -1], vec![11, 22, -1, -1, -1]]
    );
}

#[tokio::test]
async fn distinct_players_keep_distinct_preset_queues() {
    let Some(seed) = real_seed() else { return };
    let Some(package) = open_pkg() else { return };
    let router = spawn(seed, package, None);

    add(&router, "alice", "slot_34", Some(vec![1, 2, 3, 4, 5])).await;
    add(&router, "bob", "slot_34", Some(vec![6, 7, 8, 9, 10])).await;
    let alice = queue_of(&sync_data(&router, "alice").await, "CONTROL", "slot_34");
    let bob = queue_of(&sync_data(&router, "bob").await, "CONTROL", "slot_34");
    assert_eq!(alice.len(), 2);
    assert_eq!(bob.len(), 2);
    assert_eq!(alice[1], vec![1, 2, 3, 4, 5]);
    assert_eq!(bob[1], vec![6, 7, 8, 9, 10]);
}
