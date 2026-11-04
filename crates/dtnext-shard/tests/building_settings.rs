//! /building/changeBGM 与 /building/setBuildingAssist 分片层集成：
//! 真实存档（已解锁 bgm_bg_default、助战位 [309,302,47,294,259]）上的写入、400 业务拒绝与 WAL 崩溃重放。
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

fn load_save() -> Option<Arc<Vec<u8>>> {
    let path = PathBuf::from(REAL_SAVE);
    if !path.is_file() {
        eprintln!("skip: 存档不存在 {}", path.display());
        return None;
    }
    Some(Arc::new(std::fs::read(&path).expect("read save")))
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
        "dtnext-building-settings-{}-{}-{}",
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

async fn change_bgm(router: &ShardRouter, uid: &str, music: &str) -> ShardResult {
    let owned = uid.to_string();
    let music = music.to_string();
    send(router, uid, move |reply| ShardRequest::ChangeBgm {
        uid: owned,
        now: TS,
        music_id: music,
        reply,
    })
    .await
}

async fn set_assist(router: &ShardRouter, uid: &str, slot: i64, inst: i64) -> ShardResult {
    let owned = uid.to_string();
    send(router, uid, move |reply| ShardRequest::SetBuildingAssist {
        uid: owned,
        now: TS,
        slot_type: slot,
        char_inst_id: inst,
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
async fn change_bgm_switches_track_and_reports_delta() {
    let (Some(save), Some(package)) = (load_save(), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let body = ok(change_bgm(&router, "alice", "bgm_bg_default")
        .await
        .expect("changeBGM ok"));
    assert_eq!(
        modified(&body).pointer("/building/music/selected"),
        Some(&serde_json::json!("bgm_bg_default"))
    );
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/music/selected"),
        Some(&serde_json::json!("bgm_bg_default"))
    );
    // 同值再设：空增量。
    let again = ok(change_bgm(&router, "alice", "bgm_bg_default")
        .await
        .expect("changeBGM ok"));
    assert_eq!(modified(&again), &serde_json::json!({}));
}

#[tokio::test]
async fn change_bgm_rejects_unknown_track() {
    let (Some(save), Some(package)) = (load_save(), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let err = change_bgm(&router, "alice", "bgm_definitely_not_a_track")
        .await
        .expect_err("unknown track must be rejected");
    assert_eq!(err.status, 400);
    let body: serde_json::Value = serde_json::from_slice(&err.body).expect("json body");
    assert_eq!(body["code"], serde_json::json!("BGM_UNKNOWN"));
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/music/selected"),
        Some(&serde_json::json!("bgm_building_default"))
    );
}

#[tokio::test]
async fn set_assist_moves_char_between_slots() {
    let (Some(save), Some(package)) = (load_save(), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    // 真实存档 assist = [309, 302, 47, 294, 259]：把 47 号挪到 0 号位。
    let body = ok(set_assist(&router, "alice", 0, 47)
        .await
        .expect("setBuildingAssist ok"));
    assert_eq!(
        modified(&body).pointer("/building/assist"),
        Some(&serde_json::json!([47, 302, -1, 294, 259]))
    );
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/assist"),
        Some(&serde_json::json!([47, 302, -1, 294, 259]))
    );
    // 同值再设：空增量。
    let again = ok(set_assist(&router, "alice", 0, 47)
        .await
        .expect("setBuildingAssist ok"));
    assert_eq!(modified(&again), &serde_json::json!({}));
}

#[tokio::test]
async fn set_assist_rejects_unknown_char_inst() {
    let (Some(save), Some(package)) = (load_save(), open_pkg()) else {
        return;
    };
    let router = spawn(PlayerSeed::Json(save), package, None);
    let err = set_assist(&router, "alice", 0, 987_654_321)
        .await
        .expect_err("unknown inst must be rejected");
    assert_eq!(err.status, 400);
    let body: serde_json::Value = serde_json::from_slice(&err.body).expect("json body");
    assert_eq!(body["code"], serde_json::json!("CHAR_INST_NOT_FOUND"));
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/assist"),
        Some(&serde_json::json!([309, 302, 47, 294, 259]))
    );
}

#[tokio::test]
async fn settings_survive_crash_and_wal_replay() {
    let (Some(save), Some(package)) = (load_save(), open_pkg()) else {
        return;
    };
    let log_dir = temp_log_dir("replay");
    let seed = PlayerSeed::Json(Arc::clone(&save));
    {
        let router = spawn(seed.clone(), Arc::clone(&package), Some(&log_dir));
        ok(change_bgm(&router, "alice", "bgm_bg_default")
            .await
            .expect("changeBGM ok"));
        ok(set_assist(&router, "alice", 2, 309)
            .await
            .expect("setBuildingAssist ok"));
        // 不调用 router.shutdown()：Drop 只 flush/关 WAL，等价 kill -9。
    }
    let router = spawn(seed, package, Some(&log_dir));
    let state = sync_data(&router, "alice").await;
    assert_eq!(
        state.pointer("/user/building/music/selected"),
        Some(&serde_json::json!("bgm_bg_default"))
    );
    assert_eq!(
        state.pointer("/user/building/assist"),
        Some(&serde_json::json!([-1, 302, 309, 294, 259]))
    );
}
