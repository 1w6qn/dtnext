//! /building/buyLabor 分片层集成：真实存档（labor 已满 225、ap 853、中枢 5 级）上的理智兑换、
//! 余额不足的空增量与 WAL 崩溃重放。
//!
//! 真实存档或内容包缺失时跳过（纯代码仓库不依赖玩家存档与 65MB 内容包）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const TS: i64 = 1_760_000_000;

/// 存档里 labor 是满的；把 value 调到 100 才能观察到 +20 的增量。
fn seeded_save(labor: i64, ap: i64) -> Option<Arc<Vec<u8>>> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: 存档不存在 {}", path.display());
        return None;
    }
    let raw = std::fs::read(&path).expect("read save");
    let mut value: serde_json::Value = serde_json::from_slice(&raw).expect("parse save");
    value["building"]["status"]["labor"]["value"] = serde_json::json!(labor);
    value["status"]["ap"] = serde_json::json!(ap);
    Some(Arc::new(serde_json::to_vec(&value).expect("serialize save")))
}

fn open_pkg() -> Option<Arc<Package>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/pkg")
        .join(PKG_HASH);
    if !dir.join("manifest.json").is_file() {
        eprintln!("skip: 内容包不存在 {}", dir.display());
        return None;
    }
    Some(Arc::new(Package::open(dir).expect("open package")))
}

fn temp_log_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "dtnext-buy-labor-{}-{}-{}",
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
        ..ShardOptions::default()
    };
    ShardRouter::spawn(1, seed, options).unwrap()
}

async fn send<F>(router: &ShardRouter, uid: &str, make: F) -> ShardResult
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for(uid).send(make(tx)).unwrap();
    rx.await.unwrap()
}

async fn buy(router: &ShardRouter, uid: &str, cost_ap: i64) -> ShardResult {
    let owned = uid.to_string();
    send(router, uid, move |reply| ShardRequest::BuyLabor {
        uid: owned,
        now: TS,
        buy_count: None,
        cost_ap: Some(cost_ap),
        reply,
    })
    .await
}

async fn sync_data(router: &ShardRouter, uid: &str) -> serde_json::Value {
    let owned = uid.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::SyncData {
        uid: owned,
        ts: TS,
        accept_gzip: false,
        reply,
    })
    .await
    .expect("syncData ok");
    serde_json::from_slice(&reply.bytes).unwrap()
}

fn ok(reply: ShardReply) -> serde_json::Value {
    serde_json::from_slice(&reply.bytes).expect("json body")
}

fn modified(body: &serde_json::Value) -> &serde_json::Value {
    body.pointer("/playerDataDelta/modified").expect("modified")
}

#[tokio::test]
async fn buy_labor_spends_ap_and_reports_delta() {
    let (Some(save), Some(package)) = (seeded_save(100, 853), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let body = ok(buy(&router, "alice", 10).await.expect("buyLabor ok"));
    assert_eq!(
        modified(&body).pointer("/status/ap"),
        Some(&serde_json::json!(843))
    );
    assert_eq!(
        modified(&body).pointer("/building/status/labor/value"),
        Some(&serde_json::json!(120))
    );
    let state = sync_data(&router, "alice").await;
    assert_eq!(state.pointer("/user/status/ap"), Some(&serde_json::json!(843)));
    assert_eq!(
        state.pointer("/user/building/status/labor/value"),
        Some(&serde_json::json!(120))
    );
}

#[tokio::test]
async fn insufficient_ap_returns_empty_delta() {
    let (Some(save), Some(package)) = (seeded_save(100, 5), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let body = ok(buy(&router, "alice", 10).await.expect("buyLabor ok"));
    assert_eq!(modified(&body), &serde_json::json!({}));
    let state = sync_data(&router, "alice").await;
    assert_eq!(state.pointer("/user/status/ap"), Some(&serde_json::json!(5)));
    assert_eq!(
        state.pointer("/user/building/status/labor/value"),
        Some(&serde_json::json!(100))
    );
}

#[tokio::test]
async fn buy_labor_survives_crash_and_wal_replay() {
    let (Some(save), Some(package)) = (seeded_save(100, 853), open_pkg()) else {
        return;
    };
    let log_dir = temp_log_dir("replay");
    let seed = PlayerSeed::Json(Arc::clone(&save));
    {
        let router = spawn(seed.clone(), Arc::clone(&package), Some(&log_dir));
        ok(buy(&router, "alice", 10).await.expect("buyLabor ok"));
        // 不调用 router.shutdown()：Drop 只 flush/关 WAL，等价 kill -9。
    }
    let router = spawn(seed, package, Some(&log_dir));
    let state = sync_data(&router, "alice").await;
    assert_eq!(state.pointer("/user/status/ap"), Some(&serde_json::json!(843)));
    assert_eq!(
        state.pointer("/user/building/status/labor/value"),
        Some(&serde_json::json!(120))
    );
}
