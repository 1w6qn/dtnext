//! /building/batchChangeWorkChar 分片层集成：真实存档上的显式批量 / 空体全局自动 / WAL 重放。
//!
//! 真实存档或内容包缺失时跳过。存档事实（D:\develop\DoctorateTs\data\user\databases\1.json）：
//! - 12 个房间有 presetQueue；slot_15 MANUFACTURE q=[[141,11,22],[284,140,289]]（第二组心情满）
//! - slot_23 HIRE q=[[79],[240]]（79 满心情）；slot_36 MEETING q=[[213,160],[197,253]]，
//!   253 是 TRAINING 的 trainee → 该组被训练锁排除，最终应用 [213,160]
//! - slot_34 CONTROL q=[[170,190,128,278,307]] 与当前 [170,307,190,128,278] 顺序不同
//! - slot_13 TRAINING = [129,253]（trainer 129 / trainee 253）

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
        "dtnext-batch-{}-{}-{}",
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

async fn batch(
    router: &ShardRouter,
    uid: &str,
    room_slot_id: Option<&str>,
    char_inst_ids: Option<&[i64]>,
) -> serde_json::Value {
    let owned = uid.to_string();
    let slot = room_slot_id.map(str::to_string);
    let ids = char_inst_ids.map(|list| list.to_vec());
    let reply = send(router, uid, move |reply| ShardRequest::BatchChangeWorkChar {
        uid: owned,
        now: TS,
        room_slot_id: slot,
        char_inst_ids: ids,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).unwrap()
}

fn slot_ids(user: &serde_json::Value, slot: &str) -> Vec<i64> {
    user["building"]["roomSlots"][slot]["charInstIds"]
        .as_array()
        .map(|list| list.iter().filter_map(|item| item.as_i64()).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn empty_body_rotates_every_preset_queue() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let router = spawn(seed, package, None);
    let delta = batch(&router, "alice", None, None).await;
    // 至少一个房间发生变化，且 delta 只带 building 分区。
    let modified = &delta["playerDataDelta"]["modified"];
    assert!(
        modified.get("building").is_some(),
        "empty-body batch must change roomSlots: {delta}"
    );

    let sync = sync_data(&router, "alice").await;
    let user = &sync["user"];
    // 心情满的第二组被选中（slot_15 的 [141,11,22] 全部 1,713,960 → 换成满心情组）。
    assert_eq!(slot_ids(user, "slot_15"), vec![284, 140, 289]);
    // HIRE 换成满心情的 79。
    assert_eq!(slot_ids(user, "slot_23"), vec![79]);
    // MEETING 第二组含训练中的 253（TRAINING trainee）→ 被排除，仍用 [213,160]。
    assert_eq!(slot_ids(user, "slot_36"), vec![213, 160]);
    // CONTROL 只有一组，按队列顺序重排。
    assert_eq!(slot_ids(user, "slot_34"), vec![170, 190, 128, 278, 307]);
    // 训练位干员留在训练室。
    assert_eq!(slot_ids(user, "slot_13"), vec![129, 253]);
}

#[tokio::test]
async fn explicit_batch_moves_chars_across_rooms() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let router = spawn(seed, package, None);
    // 把 slot_15 的 11 派到空宿舍 slot_3（显式列表）。
    let delta = batch(&router, "bob", Some("slot_3"), Some(&[11, -1, -1, -1, -1])).await;
    let slots = &delta["playerDataDelta"]["modified"]["building"]["roomSlots"];
    assert_eq!(slots["slot_3"]["charInstIds"], serde_json::json!([11, -1, -1, -1, -1]));
    assert_eq!(slots["slot_15"]["charInstIds"], serde_json::json!([141, -1, 22]));

    let sync = sync_data(&router, "bob").await;
    assert_eq!(slot_ids(&sync["user"], "slot_3"), vec![11, -1, -1, -1, -1]);
    assert_eq!(slot_ids(&sync["user"], "slot_15"), vec![141, -1, 22]);
}

#[tokio::test]
async fn same_explicit_batch_is_idempotent() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let router = spawn(seed, package, None);
    let first = batch(&router, "carol", Some("slot_3"), Some(&[11, -1, -1, -1, -1])).await;
    assert!(first["playerDataDelta"]["modified"]["building"].is_object());
    let second = batch(&router, "carol", Some("slot_3"), Some(&[11, -1, -1, -1, -1])).await;
    let modified = &second["playerDataDelta"]["modified"];
    assert_eq!(
        modified.as_object().map(|m| m.len()).unwrap_or(1),
        0,
        "repeat batch must return empty delta: {second}"
    );
}

#[tokio::test]
async fn unknown_room_slot_is_empty_delta() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let router = spawn(seed, package, None);
    let delta = batch(&router, "dave", Some("slot_99"), Some(&[11])).await;
    assert_eq!(delta["playerDataDelta"]["modified"].as_object().map(|m| m.len()), Some(0));
    let sync = sync_data(&router, "dave").await;
    assert_eq!(slot_ids(&sync["user"], "slot_15"), vec![141, 11, 22]);
}

#[tokio::test]
async fn explicit_batch_survives_crash_and_wal_replay() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let log_dir = temp_log_dir("replay");
    {
        let router = spawn(seed.clone(), package.clone(), Some(&log_dir));
        // 派 11 到 slot_3，再派 22 到 slot_25（两次独立 WAL 记录）。
        batch(&router, "erin", Some("slot_3"), Some(&[11, -1, -1, -1, -1])).await;
        batch(&router, "erin", Some("slot_25"), Some(&[22, -1, -1])).await;
        // drop = 崩溃语义（不写快照，只 flush/关 WAL）。
    }
    let router = spawn(seed, package, Some(&log_dir));
    let sync = sync_data(&router, "erin").await;
    let user = &sync["user"];
    assert_eq!(slot_ids(user, "slot_3"), vec![11, -1, -1, -1, -1]);
    assert_eq!(slot_ids(user, "slot_25"), vec![22, -1, -1]);
    // 22 被第二个请求从 slot_15 清掉（11 已在第一个请求移走）。
    assert_eq!(slot_ids(user, "slot_15"), vec![141, -1, -1]);
}
