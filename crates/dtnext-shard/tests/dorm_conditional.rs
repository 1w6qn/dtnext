//! 条件/计数型宿舍技能的换班即时生效：分片层集成。
//!
//! 真实存档里 248 = 纯烬艾雅法拉（子职业 wandermedic =「行医」），持有
//! `dorm_rec_all&profession[000]`（基建内每名行医干员让宿舍全员 +0.06/时，最多 4 名）。
//! 心情档位（changeScale）在房间交互端点里的即时生效：分片层集成。
//!
//! 真实存档或内容包缺失时跳过。存档事实（D:\develop\DoctorateTs\data\user\databases\1.json）：
//! - slot_15 MANUFACTURE L3 = [141, 11, 22]，三人 changeScale 均 -55；
//! - slot_3 DORMITORY L5 comfort 5000，changeScale 应为 405（宿舍基础 400 + 中枢 +5）；
//! - 未进驻干员档位 0。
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
        "dtnext-mood-{}-{}-{}",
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

async fn assign(router: &ShardRouter, uid: &str, slot: &str, ids: &[i64]) -> serde_json::Value {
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

#[tokio::test]
async fn dorm_profession_count_skill_recomputes_on_assign_and_replay() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("cond");
    let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));

    // 248 = 纯烬艾雅法拉（行医）：派进空宿舍 slot_3 后，宿舍内「每名行医干员 +0.06」生效。
    let resp = assign(&router, "alice", "slot_3", &[248, -1, -1, -1, -1]).await;
    let scale = &resp["playerDataDelta"]["modified"]["building"]["chars"]["248"]["changeScale"];
    assert_eq!(
        scale,
        &serde_json::json!(411),
        "真实存档 L5/氛围 5000 + 中枢 0.05 = 4.05 → 405，再 +0.06 计数 → 411"
    );
    let synced = sync_data(&router, "alice").await;
    assert_eq!(
        synced["user"]["building"]["chars"]["248"]["changeScale"],
        serde_json::json!(411)
    );

    // drop = 崩溃语义：WAL 重放后由规则重算得到同一档位。
    drop(router);
    let restarted = spawn(seed, Arc::clone(&pkg), Some(&log_dir));
    let synced = sync_data(&restarted, "alice").await;
    assert_eq!(
        synced["user"]["building"]["chars"]["248"]["changeScale"],
        serde_json::json!(411)
    );
    drop(restarted);
    let _ = std::fs::remove_dir_all(&log_dir);
}
