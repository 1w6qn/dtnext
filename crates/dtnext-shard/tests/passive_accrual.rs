//! M2 第四切片：/building/sync 被动结算（充能恢复 / 干员心情 AP / 信赖 favor）。
//!
//! 真实存档或内容包缺失时跳过（纯代码仓库不依赖玩家存档与 65MB 内容包）。

use std::path::PathBuf;
use std::sync::Arc;

use dtnext_data::Package;
use dtnext_rules::{accrue_passive, BuildingConstants};
use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};
use dtnext_state::PlayerState;

/// 真实存档路径（本机存在才跑）。
const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
/// 内容包目录名（与 scripts/smoke*.ps1 一致）。
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
/// 晚于存档里所有 lastUpdateTime（存档时间戳在 2025-01）。
const TS: i64 = 1_760_000_000;
/// 存档里 building.status.labor.lastUpdateTime / 干员 lastApAddTime。
const SEED_TS: i64 = 1_737_728_926;
/// basicFavorPerDay=720 → 每小时 30、每秒 1/120。
const PER_SEC: f64 = 1.0 / 120.0;

fn real_save_path() -> Option<PathBuf> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: 存档不存在 {}", path.display());
        return None;
    }
    Some(path)
}

fn real_seed() -> Option<PlayerSeed> {
    let path = real_save_path()?;
    Some(PlayerSeed::Json(Arc::new(std::fs::read(&path).expect("read save"))))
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

fn real_state() -> Option<PlayerState> {
    let path = real_save_path()?;
    let text = std::fs::read_to_string(&path).expect("read save text");
    Some(PlayerState::from_save_str(&text).expect("parse save"))
}

async fn send<F>(router: &ShardRouter, uid: &str, make: F) -> ShardReply
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for(uid).send(make(tx)).unwrap();
    rx.await.unwrap().unwrap()
}

async fn building_sync(router: &ShardRouter, uid: &str, ts: i64) -> serde_json::Value {
    let owned = uid.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::BuildingSync {
        uid: owned,
        ts,
        accept_gzip: false,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).expect("building/sync json")
}

async fn sync_data(router: &ShardRouter, uid: &str, ts: i64) -> serde_json::Value {
    let owned = uid.to_string();
    let reply = send(router, uid, move |reply| ShardRequest::SyncData {
        uid: owned,
        ts,
        accept_gzip: false,
        reply,
    })
    .await;
    serde_json::from_slice(&reply.bytes).expect("syncData json")
}

#[test]
fn first_sync_advances_baselines_without_granting_favor() {
    let Some(mut state) = real_state() else { return };
    let out = accrue_passive(&mut state, &BuildingConstants::default(), TS).unwrap();
    let elapsed = (TS - SEED_TS) as f64;

    // 充能：存档 225/225 已满，时间被消费但点数不再增加。
    assert!(out.labor_advanced, "即使封顶 lastUpdateTime 也要推进");
    assert_eq!(out.labor_gain, 0, "已满时没有净增点");
    assert_eq!(
        state.get_i64(&["building", "status", "labor", "value"]),
        Some(225)
    );
    assert_eq!(
        state.get_i64(&["building", "status", "labor", "lastUpdateTime"]),
        Some(TS)
    );

    // 心情：312 名干员全部推进基准；在岗干员 11（changeScale=-55）被 clamp 到 0。
    assert_eq!(out.ap_advanced, 312);
    assert_eq!(out.ap_recovered, 0, "宿舍干员存档里都已是 8,640,000 上限");
    assert_eq!(state.get_f64(&["building", "chars", "11", "ap"]), Some(0.0));
    assert_eq!(
        state.get_f64(&["building", "chars", "11", "lastApAddTime"]),
        Some(TS as f64)
    );
    assert!(elapsed > 0.0);

    // 信赖：首次引入 lastFavorAddTime，只写基准、不发放。
    assert_eq!(out.favor_targets, 0);
    assert_eq!(
        state.get_f64(&["building", "chars", "193", "lastFavorAddTime"]),
        Some(TS as f64)
    );
    assert_eq!(
        state.get_f64(&["troop", "chars", "193", "favorPoint"]),
        Some(25570.0)
    );
}

#[test]
fn second_sync_accrues_favor_and_keeps_ap_clamped() {
    let Some(mut state) = real_state() else { return };
    let constants = BuildingConstants::default();
    accrue_passive(&mut state, &constants, TS).unwrap();
    let out = accrue_passive(&mut state, &constants, TS + 3600).unwrap();

    // 在岗 48 人 + 助战 5 人，去重后全部已有 building.chars 条目。
    assert_eq!(out.favor_targets, 48);
    let expected = 25570.0 + 3600.0 * PER_SEC;
    let favor = state
        .get_f64(&["troop", "chars", "193", "favorPoint"])
        .unwrap();
    assert!((favor - expected).abs() < 1e-9, "favor={favor} expected={expected}");
    let group = state
        .get_f64(&["troop", "charGroup", "char_377_gdglow", "favorPoint"])
        .unwrap();
    assert!((group - expected).abs() < 1e-9, "charGroup={group}");
    assert_eq!(
        state.get_f64(&["building", "chars", "193", "lastFavorAddTime"]),
        Some((TS + 3600) as f64)
    );

    // AP：在岗干员在上限 0、宿舍干员在上限 8,640,000，第二次不再变化，但基准推进。
    assert_eq!(out.ap_advanced, 312);
    assert_eq!(out.ap_recovered, 0);
    assert_eq!(state.get_f64(&["building", "chars", "11", "ap"]), Some(0.0));
    assert_eq!(
        state.get_f64(&["building", "chars", "19", "ap"]),
        Some(8_640_000.0)
    );

    // 被动结算走普通的分区+路径脏标记：delta 必须带 troop（客户端随 sync 拿到信赖）。
    let delta = state.take_delta_json().expect("delta");
    assert!(delta.contains(r#""troop""#), "delta 应含 troop: {delta}");
    assert!(delta.contains("favorPoint"), "delta 应含 favorPoint");
    assert!(delta.contains(r#""building""#));
}

#[tokio::test]
async fn building_sync_response_carries_passive_changes() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = ShardRouter::spawn(
        1,
        seed,
        ShardOptions {
            package: Some(pkg),
            ..ShardOptions::default()
        },
    )
    .unwrap();

    // 第一次 sync：建立 AP/信赖基准，响应里 building.status.labor.lastUpdateTime 前进。
    let first = building_sync(&router, "alice", TS).await;
    let modified = &first["playerDataDelta"]["modified"];
    assert!(modified["building"].is_object(), "必须下发完整 building");
    assert_eq!(modified["building"]["status"]["labor"]["lastUpdateTime"], TS);
    assert_eq!(
        modified["building"]["chars"]["193"]["lastFavorAddTime"].as_f64(),
        Some(TS as f64)
    );
    assert!(modified.get("troop").is_none(), "首次只建基准，不产生信赖增量");

    // 一小时后：信赖 +30，building/sync 的 delta 应携带 troop 变化。
    let second = building_sync(&router, "alice", TS + 3600).await;
    let modified = &second["playerDataDelta"]["modified"];
    let favor = modified["troop"]["chars"]["193"]["favorPoint"].as_f64().unwrap();
    assert!((favor - (25570.0 + 30.0)).abs() < 1e-6, "favor={favor}");
    let group = modified["troop"]["charGroup"]["char_377_gdglow"]["favorPoint"]
        .as_f64()
        .unwrap();
    assert!((group - (25570.0 + 30.0)).abs() < 1e-6, "charGroup={group}");

    // syncData 的全量 user 与 delta 后的状态一致。
    let full = sync_data(&router, "alice", TS + 3600).await;
    let user = &full["user"];
    assert_eq!(user["building"]["status"]["labor"]["lastUpdateTime"], TS + 3600);
    let favor = user["troop"]["chars"]["193"]["favorPoint"].as_f64().unwrap();
    assert!((favor - (25570.0 + 30.0)).abs() < 1e-6, "user favor={favor}");
}

#[tokio::test]
async fn distinct_players_accrue_independently() {
    let Some(seed) = real_seed() else { return };
    let Some(pkg) = open_pkg() else { return };
    let router = ShardRouter::spawn(
        2,
        seed,
        ShardOptions {
            package: Some(pkg),
            ..ShardOptions::default()
        },
    )
    .unwrap();
    // alice 连续两次 sync，bob 只做第一次：bob 不应带上 alice 的信赖增量。
    building_sync(&router, "alice", TS).await;
    building_sync(&router, "bob", TS).await;
    building_sync(&router, "alice", TS + 3600).await;
    let bob = building_sync(&router, "bob", TS).await;
    assert!(
        bob["playerDataDelta"]["modified"].get("troop").is_none(),
        "同一秒的 bob 不应重复结算（building_ticked_ts 去重）"
    );
    let bob_full = sync_data(&router, "bob", TS).await;
    assert_eq!(
        bob_full["user"]["troop"]["chars"]["193"]["favorPoint"].as_f64(),
        Some(25570.0),
        "bob 的信赖不应被 alice 推进"
    );
}
