//! /building/sync 分片侧端到端：完整 building 下发、时间线推进、缓存与最小状态降级。
//!
//! 真实存档路径不存在时跳过（纯代码仓库不依赖玩家存档）。

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;

use dtnext_shard::{PlayerSeed, ShardOptions, ShardReply, ShardRequest, ShardResult, ShardRouter};

/// 真实存档路径（本机存在才跑）。
const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";
/// 晚于存档里所有 completeWorkTime（存档时间戳在 2025-01），保证 tick 必须前移。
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

async fn send<F>(router: &ShardRouter, uid: &str, make: F) -> ShardReply
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    router.handle_for(uid).send(make(tx)).unwrap();
    rx.await.unwrap().unwrap()
}

async fn building_sync(router: &ShardRouter, uid: &str, ts: i64, accept_gzip: bool) -> ShardReply {
    let owned = uid.to_string();
    send(router, uid, move |reply| ShardRequest::BuildingSync {
        uid: owned,
        ts,
        accept_gzip,
        reply,
    })
    .await
}

fn gunzip(bytes: &[u8]) -> Vec<u8> {
    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).unwrap();
    out
}

#[tokio::test]
async fn building_sync_returns_full_building_and_future_deadlines() {
    let Some(seed) = real_seed() else { return };
    let router = ShardRouter::spawn(1, seed, ShardOptions::default()).unwrap();
    let reply = building_sync(&router, "alice", TS, false).await;
    assert!(!reply.gzip);
    assert!(
        reply.bytes.len() > 100_000,
        "building/sync identity 应含完整 building，实际 {} 字节",
        reply.bytes.len()
    );
    let json: serde_json::Value = serde_json::from_slice(&reply.bytes).unwrap();
    assert_eq!(json["ts"], TS);
    let building = &json["playerDataDelta"]["modified"]["building"];
    assert!(building.is_object(), "modified.building 必须是完整对象");
    let rooms = &building["rooms"];
    assert!(rooms["MANUFACTURE"].is_object());
    assert!(rooms["TRADING"].is_object());
    assert!(rooms["MEETING"].is_object());
    assert!(rooms["HIRE"].is_object());
    assert!(
        building["chars"].as_object().map(|chars| !chars.is_empty()).unwrap_or(false),
        "生产房间的干员排班在 building.chars 里，不能为空"
    );

    // 所有过去/缺失的 completeWorkTime 必须推进到未来（-1 = 无倒计时）或凭空消失。
    let mut checked = 0usize;
    for (_rtype, rooms_by_type) in rooms.as_object().unwrap() {
        let Some(by_type) = rooms_by_type.as_object() else { continue };
        for (_slot, room) in by_type {
            let Some(cwt) = room.get("completeWorkTime").and_then(|v| v.as_i64()) else {
                continue;
            };
            checked += 1;
            assert!(cwt == -1 || cwt >= TS, "completeWorkTime {cwt} 仍是过去值 (ts={TS})");
        }
    }
    assert!(checked > 0, "真实存档应有 completeWorkTime 字段");

    // event.building = 下一次 sync 的调度时刻，必须为未来。
    let event_ts = json["playerDataDelta"]["modified"]["event"]["building"]
        .as_i64()
        .unwrap_or(0);
    assert!(event_ts > TS, "event.building {event_ts} 不是未来时刻 (ts={TS})");
}

#[tokio::test]
async fn building_sync_gzip_matches_identity_and_is_cached() {
    let Some(seed) = real_seed() else { return };
    let router = ShardRouter::spawn(1, seed, ShardOptions::default()).unwrap();

    let identity = building_sync(&router, "alice", TS, false).await;
    assert!(!identity.gzip);
    // 同一 ts 再要一次：命中分片字节缓存，逐字节一致。
    let identity_again = building_sync(&router, "alice", TS, false).await;
    assert_eq!(identity.bytes, identity_again.bytes);

    let gz = building_sync(&router, "alice", TS, true).await;
    assert!(gz.gzip);
    assert_eq!(&gz.bytes[..2], &[0x1f, 0x8b], "gzip 魔数");
    assert_eq!(gunzip(&gz.bytes), identity.bytes.to_vec());

    // 同一 ts 的 gzip 重复请求：同样命中缓存。
    let gz_again = building_sync(&router, "alice", TS, true).await;
    assert_eq!(gz.bytes, gz_again.bytes);
}

#[tokio::test]
async fn building_sync_advances_when_ts_moves() {
    let Some(seed) = real_seed() else { return };
    let router = ShardRouter::spawn(1, seed, ShardOptions::default()).unwrap();
    let first = building_sync(&router, "alice", TS, false).await;
    let second = building_sync(&router, "alice", TS + 60, false).await;
    assert_ne!(first.bytes, second.bytes, "ts 前进后响应应重算");
    let json: serde_json::Value = serde_json::from_slice(&second.bytes).unwrap();
    assert_eq!(json["ts"], TS + 60);
    let event_ts = json["playerDataDelta"]["modified"]["event"]["building"]
        .as_i64()
        .unwrap_or(0);
    assert!(event_ts > TS + 60);
}

#[tokio::test]
async fn building_sync_works_with_minimal_state() {
    let router = ShardRouter::spawn(1, PlayerSeed::Minimal, ShardOptions::default()).unwrap();
    let reply = building_sync(&router, "new-player", TS, false).await;
    let json: serde_json::Value = serde_json::from_slice(&reply.bytes).unwrap();
    assert_eq!(json["ts"], TS);
    assert!(json["playerDataDelta"]["modified"]["building"].is_object());
}

#[tokio::test]
async fn building_sync_is_per_player() {
    let Some(seed) = real_seed() else { return };
    let router = ShardRouter::spawn(1, seed, ShardOptions::default()).unwrap();
    let a = building_sync(&router, "alice", TS, false).await;
    let b = building_sync(&router, "bob", TS, false).await;
    assert_eq!(a.bytes, b.bytes, "两个玩家从同一模板出发，tick 结果应一致");
    let a2 = building_sync(&router, "alice", TS, false).await;
    assert_eq!(a.bytes, a2.bytes);
}
