//! 制造站生产累计（M2 第二切片）：/building/sync 推进 processPoint/remain/output 并重算倒计时。
//!
//! 真实存档或内容包缺失时跳过（纯代码仓库不依赖玩家存档与 65MB 内容包）。

use std::path::PathBuf;
use std::sync::Arc;

use dtnext_data::Package;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

/// 真实存档路径（本机存在才跑）。
const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
/// 内容包目录名（与 scripts/smoke*.ps1 一致）。
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
/// 晚于存档里所有 lastUpdateTime / completeWorkTime（存档时间戳在 2025-01）。
const TS: i64 = 1_760_000_000;

fn real_seed() -> Option<PlayerSeed> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: 存档不存在 {}", path.display());
        return None;
    }
    let bytes = std::fs::read(&path).expect("read save");
    Some(PlayerSeed::Json(Arc::new(bytes)))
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

fn options(package: Option<Arc<Package>>) -> ShardOptions {
    ShardOptions {
        package,
        ..ShardOptions::default()
    }
}

async fn send<F>(router: &ShardRouter, uid: &str, make: F) -> ShardReply
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for(uid).send(make(tx)).unwrap();
    rx.await.unwrap().unwrap()
}

async fn building_sync(router: &ShardRouter, uid: &str, ts: i64) -> ShardReply {
    let owned = uid.to_string();
    send(router, uid, move |reply| ShardRequest::BuildingSync {
        uid: owned,
        ts,
        accept_gzip: false,
        reply,
    })
    .await
}

fn building_of(reply: &ShardReply) -> serde_json::Value {
    let json: serde_json::Value = serde_json::from_slice(&reply.bytes).unwrap();
    json["playerDataDelta"]["modified"]["building"].clone()
}

/// 制造站槽位字段（只读一份完整 building）。
fn room<'a>(building: &'a serde_json::Value, rtype: &str, slot: &str) -> &'a serde_json::Value {
    &building["rooms"][rtype][slot]
}

#[tokio::test]
async fn manufacture_accrues_to_completion_and_stops() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = ShardRouter::spawn(1, seed, options(Some(pkg))).unwrap();
    let reply = building_sync(&router, "alice", TS).await;
    let building = building_of(&reply);

    let slot = room(&building, "MANUFACTURE", "slot_25");
    assert_eq!(slot["remainSolutionCnt"], 0, "计划剩余应被生产耗尽");
    assert_eq!(slot["completeWorkTime"], -1, "计划耗尽后倒计时应为 -1");
    assert_eq!(slot["lastUpdateTime"], TS, "流逝时间必须落盘");
    let output = slot["outputSolutionCnt"].as_i64().unwrap_or(0);
    assert_eq!(output, 26 + 73, "outputSolutionCnt = 原 26 + 新产 73");
    // 参考实现先按 floor(pp/costPoint) 算产出、再按 remainSolutionCnt 钳制；
    // 因此计划耗尽时 processPoint 只扣掉被钳制后的 73 份成本，余料会很大（与官方一致）。
    let elapsed = (TS - 1_737_728_926) as f64;
    let expected_pp = 2838.7 + elapsed * 1.78 - 73.0 * 4320.0;
    let pp = slot["processPoint"].as_f64().unwrap_or(0.0);
    assert!((pp - expected_pp).abs() < 0.01, "余料应剩 {expected_pp}，实际 {pp}");
}

#[tokio::test]
async fn manufacture_deadline_shortens_with_progress() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = ShardRouter::spawn(1, seed.clone(), options(Some(pkg.clone()))).unwrap();
    // 存档 slot_25：lastUpdateTime=1737728926、processPoint=2838.7、speed=0.78、costPoint=4320。
    // 100s 后：pp = 2838.7 + 178 = 3016.7，倒计时 = ceil((4320-3016.7)/1.78) = 733s。
    let first_ts = 1_737_728_926 + 100;
    let first = building_sync(&router, "bob", first_ts).await;
    let slot = room(&building_of(&first), "MANUFACTURE", "slot_25").clone();
    assert_eq!(slot["remainSolutionCnt"], 73, "100s 内不足以产出");
    assert_eq!(slot["completeWorkTime"], first_ts + 733);
    assert_eq!(slot["lastUpdateTime"], first_ts);

    // 一小时后同一玩家：pp += 3600×1.78 = 6408 → 共 9424.7 → 产出 2 份（8640），余料 784.7。
    let second_ts = first_ts + 3600;
    let second = building_sync(&router, "bob", second_ts).await;
    let second_building = building_of(&second);
    let slot = room(&second_building, "MANUFACTURE", "slot_25");
    assert_eq!(slot["remainSolutionCnt"], 71);
    assert_eq!(slot["outputSolutionCnt"], 26 + 2);
    let pp = slot["processPoint"].as_f64().unwrap_or(0.0);
    assert!((pp - 784.7).abs() < 0.01, "余料应剩 784.7，实际 {pp}");
    let cwt = slot["completeWorkTime"].as_i64().unwrap_or(0);
    assert!(cwt > second_ts, "倒计时应仍在未来，实际 {cwt}");
    // 剩余 (4320-784.7)/1.78 ≈ 1986.1s → ceil 1987s。
    assert_eq!(cwt, second_ts + 1987);
}

#[tokio::test]
async fn manufacture_without_formulas_keeps_old_behavior() {
    let Some(seed) = real_seed() else { return };
    // 不提供内容包 → 无配方表 → 退回"剩余时间保持不变"的旧行为。
    let router = ShardRouter::spawn(1, seed, ShardOptions::default()).unwrap();
    let reply = building_sync(&router, "alice", TS).await;
    let slot = room(&building_of(&reply), "MANUFACTURE", "slot_25").clone();
    assert_eq!(slot["remainSolutionCnt"], 73, "无配方时不得推进生产");
    assert_eq!(slot["outputSolutionCnt"], 26);
    assert_eq!(slot["lastUpdateTime"], 1_737_728_926, "无配方时不得改时间基准");
    assert_eq!(slot["completeWorkTime"], TS + (1_737_729_759 - 1_737_728_926));
}

#[tokio::test]
async fn manufacture_accrual_is_idempotent_for_same_ts() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = ShardRouter::spawn(1, seed, options(Some(pkg))).unwrap();
    let first = building_sync(&router, "carol", TS).await;
    let second = building_sync(&router, "carol", TS).await;
    assert_eq!(first.bytes, second.bytes, "同一 ts 重复请求不得重复累计");
}
