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

/// 设施数量类技能（`manu_prod_spd&power`）投影到官方字段：`buff.sSpeed` 与 `buff.flag.ignoreGlobalSpeed`。
#[tokio::test]
async fn facility_skills_drive_s_speed_and_ignore_flag_in_the_delta() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("sspeed");
    let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));

    // 真实存档 slot_5 = [94 weedy, 97 zumama, 217 pasngr]，三人都是「每个发电站 +X%」→ 官方 sSpeed 0.75、flag 1。
    // 换成 slot_15 的三名普通 +25% 干员：speed 仍 0.78（不进 delta），sSpeed 归零、归零标记清零。
    let resp = assign(&router, "alice", "slot_5", &[141, 11, 22]).await;
    let buff = &resp["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"]["slot_5"]
        ["buff"];
    assert_eq!(
        buff["sSpeed"],
        serde_json::json!(0.0),
        "普通技能不属于设施数量类，sSpeed 应归零"
    );
    assert_eq!(
        buff["flag"]["ignoreGlobalSpeed"],
        serde_json::json!(0),
        "归零技能撤离后 ignoreGlobalSpeed 应清零"
    );
    assert!(
        buff["speed"].is_null(),
        "speed 仍是 0.78，未变化就不该出现在 delta 里"
    );

    // drop（崩溃语义）→ WAL 重放后仍由规则重算出同一组字段。
    drop(router);
    let restarted = spawn(seed, Arc::clone(&pkg), Some(&log_dir));
    let synced = sync_data(&restarted, "alice").await;
    let buff = &synced["user"]["building"]["rooms"]["MANUFACTURE"]["slot_5"]["buff"];
    assert_eq!(buff["sSpeed"], serde_json::json!(0.0));
    assert_eq!(buff["flag"]["ignoreGlobalSpeed"], serde_json::json!(0));
    assert_eq!(buff["speed"], serde_json::json!(0.78));

    drop(restarted);
    let _ = std::fs::remove_dir_all(&log_dir);
}

/// 归零技能：只抹掉「其他干员」的普通生产力，设施数量类仍然生效。
#[tokio::test]
async fn zeroing_skill_lowers_room_speed_to_facility_only() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("zero");
    let router = spawn(seed, Arc::clone(&pkg), Some(&log_dir));

    // weedy（0.45 = 3 间发电站 × 15%）+ 两名普通 +25%：普通部分被归零 → 0.03 + 0.45 = 0.48。
    let resp = assign(&router, "alice", "slot_5", &[94, 141, 11]).await;
    let buff = &resp["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"]["slot_5"]
        ["buff"];
    assert_eq!(buff["speed"], serde_json::json!(0.48));
    assert_eq!(buff["sSpeed"], serde_json::json!(0.45));

    let synced = sync_data(&router, "alice").await;
    let buff = &synced["user"]["building"]["rooms"]["MANUFACTURE"]["slot_5"]["buff"];
    assert_eq!(buff["speed"], serde_json::json!(0.48));
    // 归零标记本来已是 1（真实存档 slot_5），所以它不会出现在 delta 里。
    assert_eq!(buff["flag"]["ignoreGlobalSpeed"], serde_json::json!(1));

    drop(router);
    let _ = std::fs::remove_dir_all(&log_dir);
}
