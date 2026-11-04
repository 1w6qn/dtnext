//! 房间级心情消耗修正（buff.apCost.self）在换班端点里的即时生效：分片层集成。
//!
//! 真实存档或内容包缺失时跳过。存档事实（D:\develop\DoctorateTs\data\user\databases\1.json）：
//! - 295 = char_446_aroma，技能 `manu_formula_spd&cost` 带「心情每小时消耗 +0.25」→ apCost.self = -25；
//! - 该干员在 slot_25 MANUFACTURE 生产贵金属（官方存档 slot_25 self = {"295": -25}）。
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;
const AROMA: i64 = 295;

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
        "dtnext-apcost-{}-{}-{}",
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

fn ap_cost(delta: &serde_json::Value, slot: &str, inst: i64) -> Option<i64> {
    delta["playerDataDelta"]["modified"]["building"]["rooms"]["MANUFACTURE"][slot]["buff"]
        ["apCost"]["self"][inst.to_string()]
        .as_i64()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_a_cost_char_rewrites_room_ap_cost() {
    let (Some(seed), Some(pkg)) = (real_seed(), open_pkg()) else { return };
    let dir = temp_log_dir("move");
    let router = spawn(seed, pkg, Some(&dir));

    // 295 从 slot_25 换到 slot_15（slot_15 原本是 [141, 11, 22]）。
    let delta = assign(&router, "alice", "slot_15", &[141, AROMA, 22]).await;
    assert_eq!(ap_cost(&delta, "slot_15", AROMA), Some(-25));
    assert_eq!(ap_cost(&delta, "slot_25", AROMA), Some(0));

    let user = sync_data(&router, "alice").await;
    let self_map = &user["user"]["building"]["rooms"]["MANUFACTURE"]["slot_15"]["buff"]["apCost"]["self"];
    assert_eq!(self_map[AROMA.to_string()].as_i64(), Some(-25));
    let old_map = &user["user"]["building"]["rooms"]["MANUFACTURE"]["slot_25"]["buff"]["apCost"]["self"];
    assert_eq!(old_map[AROMA.to_string()].as_i64(), Some(0));
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn room_ap_cost_survives_crash_and_wal_replay() {
    let (Some(seed), Some(pkg)) = (real_seed(), open_pkg()) else { return };
    let dir = temp_log_dir("wal");
    {
        let router = spawn(seed.clone(), pkg.clone(), Some(&dir));
        let delta = assign(&router, "alice", "slot_15", &[141, AROMA, 22]).await;
        assert_eq!(ap_cost(&delta, "slot_15", AROMA), Some(-25));
        // drop = 崩溃语义：WAL 已 flush 但未写快照。
    }
    let router = spawn(seed, pkg, Some(&dir));
    let user = sync_data(&router, "alice").await;
    let self_map = &user["user"]["building"]["rooms"]["MANUFACTURE"]["slot_15"]["buff"]["apCost"]["self"];
    assert_eq!(self_map[AROMA.to_string()].as_i64(), Some(-25));
    router.shutdown();
}
