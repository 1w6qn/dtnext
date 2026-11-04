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
async fn assign_to_dorm_recomputes_change_scale() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    // char 11 从制造站（-55）派进空宿舍 slot_3（L5/comfort 5000 → 405）。
    let resp = assign(&router, "alice", "slot_3", &[11, -1, -1, -1, -1]).await;
    let scale = &resp["playerDataDelta"]["modified"]["building"]["chars"]["11"]["changeScale"];
    assert_eq!(scale, &serde_json::json!(405), "换班后立即重算心情档位");

    // 全量同步里也是新档位。
    let synced = sync_data(&router, "alice").await;
    assert_eq!(
        synced["user"]["building"]["chars"]["11"]["changeScale"],
        serde_json::json!(405)
    );
    // 同值再派驻：档位已稳定，空 delta。
    let again = assign(&router, "alice", "slot_3", &[11, -1, -1, -1, -1]).await;
    assert_eq!(
        again["playerDataDelta"]["modified"],
        serde_json::json!({}),
        "同值派驻重算后仍应为空 delta"
    );
}

#[tokio::test]
async fn rest_clears_change_scale_for_unstationed_chars() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = spawn(seed, pkg, None);

    // 把 141 从制造站撤下（batchRestChar 显式列表）→ 未进驻 → 档位 0。
    let owned = "bob".to_string();
    let ids = vec![141i64];
    let reply = send(&router, "bob", move |reply| ShardRequest::BatchRestChar {
        uid: owned,
        now: TS,
        char_inst_ids: Some(ids),
        reply,
    })
    .await;
    let resp: serde_json::Value = serde_json::from_slice(&reply.bytes).unwrap();
    assert_eq!(
        resp["playerDataDelta"]["modified"]["building"]["roomSlots"]["slot_15"]["charInstIds"],
        serde_json::json!([-1, 11, 22])
    );
    assert_eq!(
        resp["playerDataDelta"]["modified"]["building"]["chars"]["141"]["changeScale"],
        serde_json::json!(0),
        "撤出房间后档位归零"
    );
}

#[tokio::test]
async fn change_scale_survives_crash_and_wal_replay() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("replay");
    let router = spawn(seed, pkg.clone(), Some(&log_dir));
    assign(&router, "carol", "slot_3", &[11, -1, -1, -1, -1]).await;
    // Dropping the router = crash semantics; only the WAL is on disk.
    drop(router);

    let rebuilt = spawn(
        PlayerSeed::Json(Arc::new(std::fs::read(REAL_SAVE).unwrap())),
        pkg,
        Some(&log_dir),
    );
    let synced = sync_data(&rebuilt, "carol").await;
    assert_eq!(
        synced["user"]["building"]["roomSlots"]["slot_3"]["charInstIds"],
        serde_json::json!([11, -1, -1, -1, -1])
    );
    assert_eq!(
        synced["user"]["building"]["chars"]["11"]["changeScale"],
        serde_json::json!(405),
        "重放后档位仍由规则重算得到"
    );
    let _ = std::fs::remove_dir_all(&log_dir);
}

/// 真实存档 + 注入「患难之交」干员：菲亚梅塔 char_300_phenxi（inst 999，满心情），
/// 并把 32 号（原本在宿舍 slot_9）的心情改成 1000。
fn seed_with_phenxi() -> Option<PlayerSeed> {
    let base = real_seed()?;
    let PlayerSeed::Json(bytes) = base else {
        return None;
    };
    let mut save: serde_json::Value = serde_json::from_slice(&bytes).expect("parse save");
    save["troop"]["chars"]["999"] = serde_json::json!({
        "charId": "char_300_phenxi",
        "level": 90,
        "evolvePhase": 0
    });
    save["building"]["chars"]["999"] = serde_json::json!({
        "charId": "char_300_phenxi",
        "ap": 8_640_000,
        "changeScale": 0
    });
    save["building"]["chars"]["32"]["ap"] = serde_json::json!(1000);
    Some(PlayerSeed::Json(Arc::new(
        serde_json::to_vec(&save).expect("encode save"),
    )))
}

#[tokio::test]
async fn dorm_exchange_swaps_mood_and_survives_wal_replay() {
    let Some(seed) = seed_with_phenxi() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("exchange");
    let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));

    // slot_3 空宿舍；把 32 号（心情 1000）放在第 0 位、满心情的菲亚梅塔放在第 1 位 → 互换。
    let resp = assign(&router, "alice", "slot_3", &[32, 999, -1, -1, -1]).await;
    assert_eq!(
        resp["playerDataDelta"]["modified"]["building"]["chars"]["999"]["ap"],
        serde_json::json!(1000),
        "满心情者拿到前一位的心情"
    );
    assert_eq!(
        resp["playerDataDelta"]["modified"]["building"]["chars"]["32"]["ap"],
        serde_json::json!(8_640_000),
        "前一位拿到满心情"
    );
    // 宿舍档位随换班重算：菲亚梅塔有 dorm_recExcludeOther（自身 +2/时、不叠加其他来源）→ 200；
    // 同宿舍的 32 号按常规宿舍公式 → 405。
    assert_eq!(
        resp["playerDataDelta"]["modified"]["building"]["chars"]["999"]["changeScale"],
        serde_json::json!(200)
    );
    // 32 号原本就在另一间 L5 宿舍（档位同为 405），delta 里不会出现；用全量同步核对。

    drop(router); // 崩溃语义：只 flush WAL，不写快照
    let restarted = spawn(seed, Arc::clone(&pkg), Some(&log_dir));
    let synced = sync_data(&restarted, "alice").await;
    assert_eq!(
        synced["user"]["building"]["chars"]["999"]["ap"],
        serde_json::json!(1000)
    );
    assert_eq!(
        synced["user"]["building"]["chars"]["32"]["ap"],
        serde_json::json!(8_640_000)
    );
    assert_eq!(
        synced["user"]["building"]["chars"]["32"]["changeScale"],
        serde_json::json!(405)
    );

    drop(restarted);
    let _ = std::fs::remove_dir_all(&log_dir);
}
