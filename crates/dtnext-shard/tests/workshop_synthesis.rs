//! 加工站合成（`/building/workshopSynthesis`）分片层集成：results + delta + WAL 重放。
//!
//! 真实存档 `rooms.WORKSHOP` 只有 slot_32（L3、空槽）；合成 formula 1（碳 3112 x2 → 3131 x1，
//! 手续费 800，心情 360000）。224 = char_003_kalts（无成本类技能，心情按配方基础值）。
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};
use serde_json::json;

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;
const KALTS: i64 = 224;
const AP_FULL: i64 = 8_640_000;
const CARBON: &str = "3112";
const BRICK: &str = "3131";

/// 真实存档 + 指定碳数量 / 金币 / 加工站干员的合成场景种子。
fn synth_seed(carbon: i64, gold: i64, station: Option<i64>) -> Option<PlayerSeed> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: save not found {}", path.display());
        return None;
    }
    let raw = std::fs::read(&path).unwrap();
    let mut save: serde_json::Value = serde_json::from_slice(&raw).expect("parse real save");
    save["inventory"][CARBON] = json!(carbon);
    save["inventory"][BRICK] = json!(0);
    save["status"]["gold"] = json!(gold);
    let attrs = &mut save["building"]["roomSlots"]["slot_32"]["charInstIds"];
    *attrs = match station {
        Some(inst) => json!([inst]),
        None => json!([-1]),
    };
    save["building"]["chars"][KALTS.to_string()]["ap"] = json!(AP_FULL);
    Some(PlayerSeed::Json(Arc::new(
        serde_json::to_vec(&save).expect("serialize seed"),
    )))
}


/// 带 ws_bonus 的种子：把 char_4019_ncdeer（唯一带 `ws_bonus1_40` 的干员）派驻加工站，
/// 并把蓄力位预置成"已满 + bonusActive=1"，让第一次合成必出副产物。
fn charged_bonus_seed(carbon: i64) -> Option<PlayerSeed> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: save not found {}", path.display());
        return None;
    }
    let raw = std::fs::read(&path).unwrap();
    let mut save: serde_json::Value = serde_json::from_slice(&raw).expect("parse real save");
    save["inventory"][CARBON] = json!(carbon);
    save["inventory"][BRICK] = json!(0);
    save["building"]["roomSlots"]["slot_32"]["charInstIds"] = json!([999]);
    save["troop"]["chars"]["999"] = json!({
        "charId": "char_4019_ncdeer",
        "level": 90,
        "evolvePhase": 2,
    });
    save["building"]["chars"]["999"] = json!({ "ap": AP_FULL });
    save["building"]["status"]["workshop"] = json!({
        "bonusActive": 1,
        "bonus": { "ws_bonus1_40": [40, 40] },
    });
    Some(PlayerSeed::Json(Arc::new(
        serde_json::to_vec(&save).expect("serialize seed"),
    )))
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
        "dtnext-workshopsynth-{}-{}-{}",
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

async fn synthesize(
    router: &ShardRouter,
    uid: &str,
    formula_id: &str,
    times: i64,
) -> serde_json::Value {
    let owned = uid.to_string();
    let formula = formula_id.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::WorkshopSynthesis {
        uid: owned,
        now: TS,
        formula_id: formula,
        times,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).expect("response json")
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
    serde_json::from_slice(&reply.bytes).expect("sync json")
}

#[tokio::test]
async fn synthesis_reports_results_and_delta() {
    let Some(seed) = synth_seed(10, 10_000, Some(KALTS)) else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);
    let resp = synthesize(&router, "alice", "1", 3).await;
    assert_eq!(resp["results"], json!({"type": 3, "id": BRICK, "count": 3}));
    let modified = &resp["playerDataDelta"]["modified"];
    assert_eq!(modified["inventory"][CARBON], json!(4));
    assert_eq!(modified["inventory"][BRICK], json!(3));
    assert_eq!(modified["status"]["gold"], json!(10_000 - 2_400));
    assert_eq!(
        modified["building"]["chars"][KALTS.to_string()]["ap"],
        json!(AP_FULL - 3 * 360_000)
    );
    assert_eq!(resp["playerDataDelta"]["deleted"], json!({}));

    // 再合成 1 次：材料 4 -> 2，产物 3 -> 4。
    let resp = synthesize(&router, "alice", "1", 1).await;
    assert_eq!(resp["results"], json!({"type": 3, "id": BRICK, "count": 1}));
    let modified = &resp["playerDataDelta"]["modified"];
    assert_eq!(modified["inventory"][CARBON], json!(2));
    assert_eq!(modified["inventory"][BRICK], json!(4));

    let synced = sync_data(&router, "alice").await;
    assert_eq!(synced["user"]["inventory"][CARBON], json!(2));
    assert_eq!(synced["user"]["inventory"][BRICK], json!(4));
    assert_eq!(synced["user"]["status"]["gold"], json!(10_000 - 3_200));
    assert_eq!(
        synced["user"]["building"]["chars"][KALTS.to_string()]["ap"],
        json!(AP_FULL - 4 * 360_000)
    );
}

#[tokio::test]
async fn unaffordable_synthesis_is_a_null_result_without_changes() {
    let Some(seed) = synth_seed(1, 10_000, Some(KALTS)) else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);
    let resp = synthesize(&router, "bob", "1", 3).await;
    assert_eq!(resp["results"], serde_json::Value::Null);
    assert_eq!(resp["playerDataDelta"]["modified"], json!({}));
    assert_eq!(resp["playerDataDelta"]["deleted"], json!({}));
    let synced = sync_data(&router, "bob").await;
    assert_eq!(synced["user"]["inventory"][CARBON], json!(1));
    assert_eq!(synced["user"]["inventory"][BRICK], json!(0));
}

#[tokio::test]
async fn without_a_stationed_char_no_mood_is_spent() {
    let Some(seed) = synth_seed(10, 10_000, None) else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);
    let before = sync_data(&router, "carol").await;
    let ap_before = before["user"]["building"]["chars"][KALTS.to_string()]["ap"].clone();
    let resp = synthesize(&router, "carol", "1", 2).await;
    assert_eq!(resp["results"], json!({"type": 3, "id": BRICK, "count": 2}));
    assert_eq!(resp["playerDataDelta"]["modified"]["inventory"][CARBON], json!(6));
    let synced = sync_data(&router, "carol").await;
    assert_eq!(
        synced["user"]["building"]["chars"][KALTS.to_string()]["ap"],
        ap_before,
        "空加工站不扣心情"
    );
}

#[tokio::test]
async fn synthesis_survives_crash_and_wal_replay() {
    let Some(seed) = synth_seed(10, 10_000, Some(KALTS)) else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("replay");
    {
        let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));
        let resp = synthesize(&router, "dave", "1", 2).await;
        assert_eq!(resp["results"]["count"], json!(2));
        // 不调用 shutdown：drop 即崩溃语义（只 flush WAL，不写快照）。
    }
    let router = spawn(seed, pkg, Some(&log_dir));
    let synced = sync_data(&router, "dave").await;
    assert_eq!(synced["user"]["inventory"][CARBON], json!(6));
    assert_eq!(synced["user"]["inventory"][BRICK], json!(2));
    assert_eq!(synced["user"]["status"]["gold"], json!(10_000 - 1_600));
    assert_eq!(
        synced["user"]["building"]["chars"][KALTS.to_string()]["ap"],
        json!(AP_FULL - 2 * 360_000)
    );
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_32"]["charInstIds"][0],
        json!(KALTS)
    );
}

#[tokio::test]
async fn guaranteed_bonus_outcome_survives_crash_and_wal_replay() {
    let Some(seed) = charged_bonus_seed(20) else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("bonus-replay");
    let live_user;
    {
        let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));
        // 第一次必出副产物（bonusActive=1）；第二次按概率判定。
        let first = synthesize(&router, "erin", "1", 1).await;
        assert_eq!(first["results"]["count"], json!(1));
        let modified = &first["playerDataDelta"]["modified"];
        assert_eq!(modified["inventory"][CARBON], json!(20 - 2 + 1), "蓄力满格必出副产物 3112");
        let second = synthesize(&router, "erin", "1", 1).await;
        assert_eq!(second["results"]["count"], json!(1));
        let synced = sync_data(&router, "erin").await;
        live_user = synced["user"].clone();
        // 不调用 shutdown：drop 即崩溃语义（只 flush WAL，不写快照）。
    }
    let router = spawn(seed, pkg, Some(&log_dir));
    let synced = sync_data(&router, "erin").await;
    let replay_user = &synced["user"];
    assert_eq!(replay_user["inventory"], live_user["inventory"], "重放后的背包一致");
    assert_eq!(replay_user["status"]["gold"], live_user["status"]["gold"]);
    assert_eq!(
        replay_user["building"]["chars"]["999"]["ap"],
        live_user["building"]["chars"]["999"]["ap"],
        "重放后的心情一致"
    );
    assert_eq!(
        replay_user["building"]["status"]["workshop"],
        live_user["building"]["status"]["workshop"],
        "蓄力计数与 bonusActive 一致"
    );
    assert_eq!(
        replay_user["building"]["rooms"]["WORKSHOP"]["slot_32"]["statistic"],
        live_user["building"]["rooms"]["WORKSHOP"]["slot_32"]["statistic"],
        "无副产物计数一致"
    );
}
