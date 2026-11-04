//! /building/useOnePresetQueue 分片层集成：真实存档上的预设队列应用 / 训练位排除 / WAL 重放。
//!
//! 真实存档事实（D:\develop\DoctorateTs\data\user\databases\1.json）：
//! - slot_34 CONTROL 当前 [170,307,190,128,278]，唯一预设组 [170,190,128,278,307]
//! - slot_36 MEETING 当前 [213,160]，预设组 [[213,160],[197,253]]；253 是 TRAINING trainee → 该组被排除
//! ⇒ 应用 slot_34 会重排顺序；应用 slot_36 因唯一可用组与当前相同而得到空 delta。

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
        "dtnext-preset-{}-{}-{}",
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

async fn use_preset(router: &ShardRouter, uid: &str, slot: &str) -> serde_json::Value {
    let owned = uid.to_string();
    let slot_id = slot.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::UseOnePresetQueue {
        uid: owned,
        now: TS,
        room_slot_id: slot_id,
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
async fn applies_preset_group_and_reports_path_delta() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let router = spawn(seed, package, None);
    let delta = use_preset(&router, "frank", "slot_34").await;
    let slots = &delta["playerDataDelta"]["modified"]["building"]["roomSlots"];
    assert_eq!(
        slots["slot_34"]["charInstIds"],
        serde_json::json!([170, 190, 128, 278, 307])
    );
    let sync = sync_data(&router, "frank").await;
    assert_eq!(
        slot_ids(&sync["user"], "slot_34"),
        vec![170, 190, 128, 278, 307]
    );
}

#[tokio::test]
async fn training_locked_group_is_skipped_and_same_group_is_noop() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let router = spawn(seed, package, None);
    // slot_36 的两组里第二组含训练位干员 253，只能选第一组；而当前排班恰好就是第一组 → 空 delta。
    let delta = use_preset(&router, "frank", "slot_36").await;
    assert_eq!(
        delta,
        serde_json::json!({"playerDataDelta":{"modified":{},"deleted":{}}})
    );
    let sync = sync_data(&router, "frank").await;
    assert_eq!(slot_ids(&sync["user"], "slot_36"), vec![213, 160]);
}

#[tokio::test]
async fn unknown_slot_or_room_without_queue_is_empty_delta() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let router = spawn(seed, package, None);
    for slot in ["slot_99", "slot_2", ""] {
        let delta = use_preset(&router, "frank", slot).await;
        assert_eq!(
            delta,
            serde_json::json!({"playerDataDelta":{"modified":{},"deleted":{}}}),
            "slot {slot} should be a no-op"
        );
    }
}

#[tokio::test]
async fn use_preset_survives_crash_and_wal_replay() {
    let (Some(package), Some(seed)) = (open_pkg(), real_seed()) else {
        return;
    };
    let log_dir = temp_log_dir("replay");
    {
        let router = spawn(seed.clone(), package.clone(), Some(&log_dir));
        use_preset(&router, "frank", "slot_34").await;
        // drop = 崩溃语义（不写快照，只 flush/关 WAL）。
    }
    let router = spawn(seed, package, Some(&log_dir));
    let sync = sync_data(&router, "frank").await;
    assert_eq!(
        slot_ids(&sync["user"], "slot_34"),
        vec![170, 190, 128, 278, 307]
    );
}
