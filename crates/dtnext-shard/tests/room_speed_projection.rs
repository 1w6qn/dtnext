//! 房间生产系数投影在换班端点里的即时生效：分片层集成。
//!
//! 真实存档 `rooms.POWER`：slot_26 [193] 0.25、slot_16 [179] 0.20、slot_7 [41] 0.15；
//! 41 的 `power_rec_spd` 提供 +10%，基础 +5%。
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
        "dtnext-speed-{}-{}-{}",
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
async fn assigning_power_char_rewrites_labor_speed_and_survives_wal_replay() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("proj");
    let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));

    // 换人：slot_16 [179] -> [41]，laborSpeed 0.20 -> 0.15。
    let resp = assign(&router, "alice", "slot_16", &[41]).await;
    assert_eq!(
        resp["playerDataDelta"]["modified"]["building"]["rooms"]["POWER"]["slot_16"]["buff"]
            ["laborSpeed"],
        serde_json::json!(0.15),
        "除心情档位外，房间生产系数也要随换班重算"
    );

    let synced = sync_data(&router, "alice").await;
    assert_eq!(
        synced["user"]["building"]["rooms"]["POWER"]["slot_16"]["buff"]["laborSpeed"],
        serde_json::json!(0.15)
    );

    // 撤下换回 179：投影回到官方 0.20。
    let resp = assign(&router, "alice", "slot_16", &[179]).await;
    assert_eq!(
        resp["playerDataDelta"]["modified"]["building"]["rooms"]["POWER"]["slot_16"]["buff"]
            ["laborSpeed"],
        serde_json::json!(0.20)
    );

    // 再换成 41，drop（崩溃语义）→ WAL 重放后投影仍是 0.15。
    assign(&router, "alice", "slot_16", &[41]).await;
    drop(router);
    let restarted = spawn(seed, Arc::clone(&pkg), Some(&log_dir));
    let synced = sync_data(&restarted, "alice").await;
    assert_eq!(
        synced["user"]["building"]["rooms"]["POWER"]["slot_16"]["buff"]["laborSpeed"],
        serde_json::json!(0.15),
        "重放后系数由规则重算得到"
    );

    drop(restarted);
    let _ = std::fs::remove_dir_all(&log_dir);
}
