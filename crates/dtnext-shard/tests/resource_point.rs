//! 资源点房间投影（`rooms.*.buff.point`）在换班端点里的即时生效：分片层集成。
//!
//! 真实存档或内容包缺失时跳过。存档事实（D:\develop\DoctorateTs\data\user\databases\1.json）：
//! - 唯一非空 point 是 `MANUFACTURE.slot_25.buff.point = {bd_malist: 64}`，持有者 char_4054_malist（inst 198）；
//! - slot_15 = [141, 11, 22]（同为 MANUFACTURE L3），slot_25 = [249, 198, 295]。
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
        "dtnext-rp-{}-{}-{}",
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

fn point_of(save: &serde_json::Value, room: &str, slot: &str, tag: &str) -> Option<i64> {
    save["user"]["building"]["rooms"][room][slot]["buff"]["point"][tag].as_i64()
}

fn speed_of(save: &serde_json::Value, room: &str, slot: &str) -> Option<f64> {
    save["user"]["building"]["rooms"][room][slot]["buff"]["speed"].as_f64()
}

#[tokio::test]
async fn moving_the_robot_holder_moves_the_room_point() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("move");
    let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));

    // 把 malist（198）从 slot_25 换到 slot_15：slot_25 归零、slot_15 得到 64。
    let resp = assign(&router, "alice", "slot_15", &[198, -1, 22]).await;
    let modified = &resp["playerDataDelta"]["modified"];
    assert_eq!(
        modified["building"]["rooms"]["MANUFACTURE"]["slot_25"]["buff"]["point"]["bd_malist"],
        serde_json::json!(0),
        "旧房间的工程机器人归零"
    );
    assert_eq!(
        modified["building"]["rooms"]["MANUFACTURE"]["slot_15"]["buff"]["point"]["bd_malist"],
        serde_json::json!(64),
        "新房间按全基建设施等级和得到 64"
    );

    let synced = sync_data(&router, "alice").await;
    assert_eq!(point_of(&synced, "MANUFACTURE", "slot_15", "bd_malist"), Some(64));
    assert_eq!(point_of(&synced, "MANUFACTURE", "slot_25", "bd_malist"), Some(0));

    drop(router); // 崩溃语义：只 flush WAL，不写快照
    let restarted = spawn(seed, Arc::clone(&pkg), Some(&log_dir));
    let synced = sync_data(&restarted, "alice").await;
    assert_eq!(
        point_of(&synced, "MANUFACTURE", "slot_15", "bd_malist"),
        Some(64),
        "WAL 重放后投影保持"
    );
    drop(restarted);
    let _ = std::fs::remove_dir_all(&log_dir);
}

#[tokio::test]
async fn real_save_projection_is_a_no_op() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);
    // syncData 不触发换班，但物化时会重算；官方值应保持一致。
    let synced = sync_data(&router, "alice").await;
    assert_eq!(point_of(&synced, "MANUFACTURE", "slot_25", "bd_malist"), Some(64));
    assert_eq!(point_of(&synced, "MANUFACTURE", "slot_15", "bd_malist"), None);
    assert_eq!(point_of(&synced, "DORMITORY", "slot_28", "bd_malist"), None);
}

/// 资源点消费端：撤下工程机器人持有者后，制造站的生产系数与房间资源点同时回落。
#[tokio::test]
async fn removing_the_robot_holder_drops_speed_and_point() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("speed");
    let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));

    // slot_25 = [249, 198, 295]；198（malist）是工程机器人来源，撤下后池空。
    let resp = assign(&router, "alice", "slot_25", &[249, 295, -1]).await;
    let modified = &resp["playerDataDelta"]["modified"];
    let buff = &modified["building"]["rooms"]["MANUFACTURE"]["slot_25"]["buff"];
    assert_eq!(buff["point"]["bd_malist"], serde_json::json!(0), "资源点归零");
    assert_eq!(buff["speed"], serde_json::json!(0.58), "0.78 - 0.20（4 组机器人 x 5%）");
    // 至简同时是杜林族：撤下后 `trade_ord_line_durin` 少一条赤金产线，贸易站订单效率回落。
    assert_eq!(
        modified["building"]["rooms"]["TRADING"]["slot_6"]["buff"]["speed"],
        serde_json::json!(0.28),
        "赤金线 4 -> 3：冰酿 2x5% + 图耶 5% + 绮良 5% + 基础 3%"
    );

    let synced = sync_data(&router, "alice").await;
    assert_eq!(point_of(&synced, "MANUFACTURE", "slot_25", "bd_malist"), Some(0));
    assert_eq!(speed_of(&synced, "MANUFACTURE", "slot_25"), Some(0.58));
    assert_eq!(speed_of(&synced, "TRADING", "slot_6"), Some(0.28));

    drop(router); // 崩溃语义：只 flush WAL，不写快照
    let restarted = spawn(seed, Arc::clone(&pkg), Some(&log_dir));
    let synced = sync_data(&restarted, "alice").await;
    assert_eq!(
        speed_of(&synced, "MANUFACTURE", "slot_25"),
        Some(0.58),
        "WAL 重放后消费端投影保持"
    );
    assert_eq!(speed_of(&synced, "TRADING", "slot_6"), Some(0.28));
    drop(restarted);
    let _ = std::fs::remove_dir_all(&log_dir);
}
