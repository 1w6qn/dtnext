//! /building/batchRestChar 分片层集成：显式清岗 / 自动补宿舍 / 满心情让位 / WAL 重放。
//!
//! 真实存档或内容包缺失时跳过。存档事实（D:\develop\DoctorateTs\data\user\databases\1.json）：
//! - 312 个 building.chars，只有 43 个被房间占用；未占用干员 ap 基本都是 8,640,000（没有 ap==0 的）
//! - 宿舍 4 间：slot_28 [27,79,263,46,53]、slot_20 [205,279,289,135,19]、
//!   slot_9 [-1,32,121,-1,-1]、slot_3 [-1,-1,-1,-1,-1]
//! - 制造站 slot_15 = [141,11,22]
//! ⇒ 真实存档上空体 batchRestChar 恒为空 delta；补床/让位必须用改过存档的种子。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;
const FULL_AP: i64 = 8_640_000;

fn load_save() -> Option<serde_json::Value> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: save not found {}", path.display());
        return None;
    }
    Some(serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap())
}

fn seed_from(save: &serde_json::Value) -> PlayerSeed {
    PlayerSeed::Json(Arc::new(serde_json::to_vec(save).unwrap()))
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
        "dtnext-rest-{}-{}-{}",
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

async fn rest(router: &ShardRouter, uid: &str, ids: Option<&[i64]>) -> serde_json::Value {
    let owned = uid.to_string();
    let list = ids.map(|list| list.to_vec());
    let reply = send(router, uid, move |reply| ShardRequest::BatchRestChar {
        uid: owned,
        now: TS,
        char_inst_ids: list,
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

/// 把某张床边干员的 AP 清零，并返回该 instId。优先选「本来就有空床」的宿舍，
/// 这样测试断言不受「满心情让位」影响。
fn seed_moodless_candidate(save: &mut serde_json::Value) -> i64 {
    let occupied: Vec<i64> = save["building"]["roomSlots"]
        .as_object()
        .expect("roomSlots")
        .values()
        .filter_map(|slot| slot.get("charInstIds"))
        .filter_map(|value| value.as_array())
        .flat_map(|list| list.iter().filter_map(|item| item.as_i64()))
        .filter(|id| *id > 0)
        .collect();
    let chars = save["building"]["chars"].as_object_mut().expect("chars");
    let mut keys: Vec<i64> = chars
        .keys()
        .filter_map(|key| key.parse::<i64>().ok())
        .collect();
    keys.sort_unstable();
    let inst = *keys
        .iter()
        .find(|id| !occupied.contains(id))
        .expect("no free char");
    let entry = chars
        .get_mut(&inst.to_string())
        .expect("char entry")
        .as_object_mut()
        .expect("char object");
    entry.insert("ap".to_string(), serde_json::json!(0));
    inst
}

#[tokio::test]
async fn explicit_clear_removes_char_from_post() {
    let (Some(package), Some(save)) = (open_pkg(), load_save()) else {
        return;
    };
    let router = spawn(seed_from(&save), package, None);
    let delta = rest(&router, "eric", Some(&[11])).await;
    let slots = &delta["playerDataDelta"]["modified"]["building"]["roomSlots"];
    assert!(
        slots.is_object(),
        "显式清岗应带来 roomSlots delta: {delta}"
    );
    let sync = sync_data(&router, "eric").await;
    assert_eq!(slot_ids(&sync["user"], "slot_15"), vec![141, -1, 22]);
}

#[tokio::test]
async fn empty_body_on_real_save_is_noop() {
    let (Some(package), Some(save)) = (open_pkg(), load_save()) else {
        return;
    };
    // 真实存档里没有被占用的 ap==0 干员，也没有空宿舍床位问题 → 空体恒为 no-op。
    let router = spawn(seed_from(&save), package, None);
    let delta = rest(&router, "eric", None).await;
    assert_eq!(
        delta,
        serde_json::json!({"playerDataDelta":{"modified":{},"deleted":{}}}),
        "真实存档空体休息应返回空 delta"
    );
    let sync = sync_data(&router, "eric").await;
    assert_eq!(slot_ids(&sync["user"], "slot_15"), vec![141, 11, 22]);
}

#[tokio::test]
async fn locked_dorm_fills_empty_bed_without_evicting() {
    let (Some(package), Some(save)) = (open_pkg(), load_save()) else {
        return;
    };
    let mut save = save;
    let candidate = seed_moodless_candidate(&mut save);
    // slot_20 是第一优先宿舍（长度 5，按长度降序 + 槽位名升序）；锁上它、并把 0 号床空出来。
    save["building"]["roomSlots"]["slot_20"]["charInstIds"] = serde_json::json!([-1, 279, 289, 135, 19]);
    save["building"]["presetQueues"] = serde_json::json!({"slot_20": {"locked": true}});
    let router = spawn(seed_from(&save), package, None);
    let delta = rest(&router, "eric", None).await;
    let slots = &delta["playerDataDelta"]["modified"]["building"]["roomSlots"];
    assert_eq!(slots["slot_20"]["charInstIds"], serde_json::json!([candidate, 279, 289, 135, 19]));
    let sync = sync_data(&router, "eric").await;
    assert_eq!(
        slot_ids(&sync["user"], "slot_20"),
        vec![candidate, 279, 289, 135, 19]
    );
}

#[tokio::test]
async fn full_mood_dorm_char_is_evicted_for_candidate() {
    let (Some(package), Some(save)) = (open_pkg(), load_save()) else {
        return;
    };
    let mut save = save;
    let candidate = seed_moodless_candidate(&mut save);
    // 未锁定 + 满心情 → 参考实现会把 0 号床的干员换成心情耗尽的候选。
    let victim = save["building"]["chars"]["205"]["ap"].as_i64().unwrap_or(0);
    assert!(victim >= FULL_AP, "slot_20 首位干员应满心情，实际 {victim}");
    let router = spawn(seed_from(&save), package, None);
    let delta = rest(&router, "eric", None).await;
    let slots = &delta["playerDataDelta"]["modified"]["building"]["roomSlots"];
    assert_eq!(slots["slot_20"]["charInstIds"], serde_json::json!([candidate, 279, 289, 135, 19]));
    let sync = sync_data(&router, "eric").await;
    assert_eq!(slot_ids(&sync["user"], "slot_20")[0], candidate);
}

#[tokio::test]
async fn rest_survives_crash_and_wal_replay() {
    let (Some(package), Some(save)) = (open_pkg(), load_save()) else {
        return;
    };
    let log_dir = temp_log_dir("replay");
    {
        let router = spawn(seed_from(&save), package.clone(), Some(&log_dir));
        rest(&router, "eric", Some(&[11, 22])).await;
        // drop = 崩溃语义（不写快照，只 flush/关 WAL）。
    }
    let router = spawn(seed_from(&save), package, Some(&log_dir));
    let sync = sync_data(&router, "eric").await;
    assert_eq!(slot_ids(&sync["user"], "slot_15"), vec![141, -1, -1]);
}
