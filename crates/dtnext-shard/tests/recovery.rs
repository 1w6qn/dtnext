//! 分片持久化端到端：WAL 重放、快照+尾部重放、LRU 冷存储恢复、优雅关停快照。
//!
//! 用 drop(router) 模拟 kill -9（通道关闭 → 只 flush/关闭 WAL，不写最终快照）；
//! 内容包缺失时跳过（纯代码仓库不依赖 65MB 内容包）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};
use dtnext_state::PlayerState;

const HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_700_000_000;

fn open_pkg() -> Option<Arc<Package>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/pkg")
        .join(HASH);
    if !dir.join("manifest.json").is_file() {
        eprintln!("skip: 内容包不存在 {}", dir.display());
        return None;
    }
    Some(Arc::new(Package::open(dir).expect("open package")))
}

/// 种子模板：inventory 30011=10，礼包 2 份（与 use_item_flow 一致）。
fn seed() -> PlayerSeed {
    let mut state = PlayerState::default_minimal();
    state.set_i64(&["inventory", "30011"], 10).unwrap();
    state
        .set_i64(&["consumable", "itempack_mod_6", "", "count"], 2)
        .unwrap();
    PlayerSeed::Json(Arc::new(state.to_bytes()))
}

fn temp_log_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "dtnext-recovery-{}-{}-{}",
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

fn spawn(
    dir: &Path,
    package: Arc<Package>,
    max_players: usize,
    snapshot_interval_ms: u64,
) -> ShardRouter {
    let options = ShardOptions {
        log_dir: Some(dir.to_path_buf()),
        package: Some(package),
        max_players_per_shard: max_players,
        snapshot_interval_ms,
    };
    ShardRouter::spawn(1, seed(), options).unwrap()
}

async fn send<F>(router: &ShardRouter, uid: &str, make: F) -> ShardResult
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for(uid).send(make(tx)).unwrap();
    rx.await.unwrap()
}

async fn sync_data(router: &ShardRouter, uid: &str, ts: i64) -> serde_json::Value {
    let owned = uid.to_string();
    let reply: ShardReply = send(router, uid, move |reply| ShardRequest::SyncData {
        uid: owned,
        ts,
        accept_gzip: false,
        reply,
    })
    .await
    .unwrap();
    serde_json::from_slice(&reply.bytes).unwrap()
}

async fn use_item(
    router: &ShardRouter,
    uid: &str,
    item_id: &str,
    inst_id: Option<&str>,
    count: i64,
) -> ShardResult {
    let owned = uid.to_string();
    let item = item_id.to_string();
    let inst = inst_id.map(str::to_string);
    send(router, uid, move |reply| ShardRequest::UseItem {
        uid: owned,
        now: TS,
        item_id: item,
        inst_id: inst,
        count,
        reply,
    })
    .await
}

/// 从 syncData 响应里取 inventory[30011]。
fn inventory(json: &serde_json::Value) -> i64 {
    json["user"]["inventory"]["30011"]
        .as_i64()
        .expect("inventory 30011 is missing")
}

fn shard_dir(dir: &Path) -> PathBuf {
    dir.join("shard-0")
}

fn wal_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .map(|name| name.starts_with("wal-") && name.ends_with(".log"))
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

fn wal_bytes(dir: &Path) -> u64 {
    wal_files(dir)
        .iter()
        .filter_map(|path| std::fs::metadata(path).ok())
        .map(|meta| meta.len())
        .sum()
}

/// 等待快照文件出现（快照在响应发出后由分片线程写，测试里轮询观察）。
fn wait_for_snapshot(dir: &Path) -> bool {
    let path = shard_dir(dir).join("snapshot.bin");
    for _ in 0..200 {
        if path.is_file() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

#[tokio::test]
async fn wal_replay_restores_state_after_crash() {
    let Some(pkg) = open_pkg() else { return };
    let dir = temp_log_dir("replay");

    {
        let router = spawn(&dir, pkg.clone(), 16, 0);
        let first = sync_data(&router, "1001", TS).await;
        assert_eq!(inventory(&first), 10);
        use_item(&router, "1001", "30011", None, 3)
            .await
            .expect("use material");
        let other = sync_data(&router, "1002", TS + 1).await;
        assert_eq!(other["user"]["pushFlags"]["status"], TS + 1);
        // drop = 通道关闭 → 只 flush WAL、不写快照（模拟 kill -9）
        drop(router);
    }

    let shard = shard_dir(&dir);
    assert!(!shard.join("snapshot.bin").exists(), "crash path must not write snapshot");
    assert!(!wal_files(&shard).is_empty(), "wal file must exist after crash");

    let router = spawn(&dir, pkg, 16, 0);
    let restored = sync_data(&router, "1001", TS).await;
    // 10 - 3 = 7：useItem 恰好重放一次（多放一次会变成 4）
    assert_eq!(inventory(&restored), 7);
    let other = sync_data(&router, "1002", TS + 1).await;
    assert_eq!(other["user"]["inventory"]["30011"], 10);
    drop(router);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn snapshot_plus_tail_recovery() {
    let Some(pkg) = open_pkg() else { return };
    let dir = temp_log_dir("snapshot");

    // interval=200ms：先等过间隔、再发一个请求触发周期快照检查；
    // 随后立刻做的尾部操作距快照很近，不会再次触发快照，从而保证尾部记录留在 WAL 里。
    let router = spawn(&dir, pkg.clone(), 16, 200);
    let _ = sync_data(&router, "2001", TS).await;
    use_item(&router, "2001", "30011", None, 2)
        .await
        .expect("use material"); // 10 -> 8
    std::thread::sleep(std::time::Duration::from_millis(250));
    let after_snapshot = sync_data(&router, "2001", TS).await;
    assert_eq!(inventory(&after_snapshot), 8);
    assert!(
        wait_for_snapshot(&dir),
        "periodic snapshot was not written"
    );

    // 快照之后的尾部记录：8 -> 7，随后崩溃
    use_item(&router, "2001", "30011", None, 1)
        .await
        .expect("use material");
    drop(router);

    let shard = shard_dir(&dir);
    assert!(shard.join("snapshot.bin").is_file());
    assert!(!wal_files(&shard).is_empty(), "tail wal must be kept");
    assert!(wal_bytes(&shard) > 0, "tail record must still be in wal");

    let router = spawn(&dir, pkg, 16, 200);
    let restored = sync_data(&router, "2001", TS).await;
    assert_eq!(inventory(&restored), 7);
    drop(router);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn evicted_player_state_survives_restart() {
    let Some(pkg) = open_pkg() else { return };
    let dir = temp_log_dir("cold");

    {
        // max_players=2：alice 被 bob/carol 挤出常驻 map → 进 cold.log
        let router = spawn(&dir, pkg.clone(), 2, 0);
        let _ = sync_data(&router, "alice", TS).await;
        use_item(&router, "alice", "30011", None, 1)
            .await
            .expect("use material"); // 10 -> 9
        let _ = sync_data(&router, "bob", TS).await;
        let _ = sync_data(&router, "carol", TS).await; // 淘汰 alice
        // 同进程内重新访问：从 cold.log 物化
        let reloaded = sync_data(&router, "alice", TS).await;
        assert_eq!(inventory(&reloaded), 9);
        drop(router);
    }

    let router = spawn(&dir, pkg, 2, 0);
    let restored = sync_data(&router, "alice", TS).await;
    assert_eq!(inventory(&restored), 9);
    drop(router);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn graceful_shutdown_writes_final_snapshot() {
    let Some(pkg) = open_pkg() else { return };
    let dir = temp_log_dir("shutdown");

    let router = spawn(&dir, pkg.clone(), 16, 0);
    let _ = sync_data(&router, "3001", TS).await;
    use_item(&router, "3001", "30011", None, 4)
        .await
        .expect("use material"); // 10 -> 6
    router.shutdown();
    drop(router);

    let shard = shard_dir(&dir);
    assert!(shard.join("snapshot.bin").is_file(), "shutdown must snapshot");
    // 快照覆盖全部记录 → 覆盖过的 WAL 文件应被清掉，仅留空的新 WAL
    let wal = wal_files(&shard);
    assert_eq!(wal.len(), 1, "covered wal files should be deleted: {wal:?}");
    assert_eq!(
        std::fs::metadata(&wal[0]).unwrap().len(),
        0,
        "new wal should be empty right after shutdown snapshot"
    );

    let router = spawn(&dir, pkg, 16, 0);
    let restored = sync_data(&router, "3001", TS).await;
    assert_eq!(inventory(&restored), 6);
    drop(router);
    std::fs::remove_dir_all(&dir).ok();
}
