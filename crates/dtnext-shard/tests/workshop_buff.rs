//! 加工站 buff 投影在换班端点里的即时生效：分片层集成。
//!
//! 真实存档 `rooms.WORKSHOP` 只有 slot_32（L3、空槽），官方 buff 为中性结构；
//! 224 = char_003_kalts（`workshop_proc_probability[040]`：任意材料 +70%）。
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
        "dtnext-workshop-{}-{}-{}",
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
async fn assigning_workshop_char_projects_buff_and_survives_wal_replay() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let log_dir = temp_log_dir("buff");
    let router = spawn(seed.clone(), Arc::clone(&pkg), Some(&log_dir));

    // 空加工站的中性投影与官方一致：不产生 buff 路径。
    let synced = sync_data(&router, "alice").await;
    assert_eq!(
        synced["user"]["building"]["rooms"]["WORKSHOP"]["slot_32"]["buff"]["rate"]["W_BUILDING"],
        serde_json::json!(1)
    );

    // 派驻 char_003_kalts（任意材料 +70%）→ 概率倍率 1.7。
    let resp = assign(&router, "alice", "slot_32", &[224]).await;
    let buff = &resp["playerDataDelta"]["modified"]["building"]["rooms"]["WORKSHOP"]["slot_32"]
        ["buff"];
    assert_eq!(buff["rate"]["W_BUILDING"], serde_json::json!(1.7));
    assert_eq!(buff["rate"]["W_EVOLVE"], serde_json::json!(1.7));
    assert_eq!(buff["rate"]["W_SKILL"], serde_json::json!(1.7));
    assert_eq!(buff["rate"]["W_ASC"], serde_json::json!(1.7));
    assert_eq!(buff["rate"]["all"], serde_json::json!(1));

    // 撤下 → 恢复中性结构。
    let cleared = assign(&router, "alice", "slot_32", &[-1]).await;
    let buff = &cleared["playerDataDelta"]["modified"]["building"]["rooms"]["WORKSHOP"]["slot_32"]
        ["buff"];
    assert_eq!(buff["rate"]["W_BUILDING"], serde_json::json!(1));

    // 再派驻，然后 drop（崩溃语义）→ WAL 重放后投影仍在。
    assign(&router, "alice", "slot_32", &[224]).await;
    drop(router);
    let restarted = spawn(seed, Arc::clone(&pkg), Some(&log_dir));
    let synced = sync_data(&restarted, "alice").await;
    assert_eq!(
        synced["user"]["building"]["rooms"]["WORKSHOP"]["slot_32"]["buff"]["rate"]
            ["W_BUILDING"],
        serde_json::json!(1.7),
        "重放后投影由规则重算得到"
    );

    drop(restarted);
    let _ = std::fs::remove_dir_all(&log_dir);
}
