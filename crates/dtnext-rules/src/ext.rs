//! 服务端扩展分区 `dnExt`：不属于客户端协议的状态。
//!
//! 早期实现把「客户端忽略的附加键」直接塞进业务分区（`dungeon.pendingBattle`、
//! `dungeon.lastBattle`、`dungeon.battleReplays`、`crisis.pendingBattle`、
//! `tower.current.pendingBattle`、`recalRune.pendingBattle`、`trainingGround.pendingBattle`、
//! `openServer.openServerRefreshDay`、
//! `gacha` 的保底计数等）。这些键会随 syncData 下发给客户端，污染客户端契约。
//!
//! 现在统一搬进服务端专用分区 `dnExt`：dtnext-state 保证它**既不出现在 user_bytes 全量响应、
//! 也不出现在 playerDataDelta**，但会随 redb 状态库落盘、随 WAL 重放存在。
//! 旧存档的迁移在玩家物化（materialize）时执行一次，见 `migrate`。

use dtnext_state::PlayerState;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

/// 服务端扩展分区名（与 dtnext-state 的常量保持一致）。
pub const EXT: &str = dtnext_state::EXT_PARTITION;

fn with_ext_path<T>(path: &[&str], visit: impl FnOnce(&[&str]) -> T) -> T {
    let mut keys = [EXT; 8];
    if path.len() < keys.len() {
        keys[1..=path.len()].copy_from_slice(path);
        visit(&keys[..=path.len()])
    } else {
        let mut keys = Vec::with_capacity(path.len() + 1);
        keys.push(EXT);
        keys.extend_from_slice(path);
        visit(&keys)
    }
}

/// 读 `dnExt` 下的路径（不存在返回 None）。
pub fn ext_get(state: &mut PlayerState, path: &[&str]) -> Option<Value> {
    with_ext_path(path, |keys| state.get(keys))
}

/// 写 `dnExt` 下的路径（中间缺失的键按空对象补齐）。
pub fn ext_set(
    state: &mut PlayerState,
    path: &[&str],
    value: Value,
) -> Result<bool, crate::RuleError> {
    Ok(with_ext_path(path, |keys| state.set_value(keys, value))?)
}

/// 缺失时返回 None，已有记录解码失败则上报存档错误。
pub fn ext_read<T: DeserializeOwned>(
    state: &mut PlayerState,
    path: &[&str],
) -> Result<Option<T>, crate::RuleError> {
    Ok(ext_get(state, path).map(serde_json::from_value).transpose()?)
}

pub fn ext_write(
    state: &mut PlayerState,
    path: &[&str],
    record: &impl Serialize,
) -> Result<bool, crate::RuleError> {
    ext_set(state, path, serde_json::to_value(record)?)
}

/// 删除 `dnExt` 下的路径。
pub fn ext_remove(state: &mut PlayerState, path: &[&str]) -> Result<bool, crate::RuleError> {
    Ok(with_ext_path(path, |keys| state.remove_value(keys))?)
}

pub fn ext_get_str(state: &mut PlayerState, path: &[&str]) -> Option<String> {
    with_ext_path(path, |keys| state.get_str(keys))
}

/// 读 `dnExt` 下的整数。
pub fn ext_get_i64(state: &mut PlayerState, path: &[&str]) -> Option<i64> {
    with_ext_path(path, |keys| state.get_i64(keys))
}

/// 写 `dnExt` 下的整数。
pub fn ext_set_i64(
    state: &mut PlayerState,
    path: &[&str],
    value: i64,
) -> Result<bool, crate::RuleError> {
    ext_set(state, path, serde_json::Value::from(value))
}

/// `dnExt` 下某个对象的键列表（缺省为空）。
pub fn ext_object_keys(state: &mut PlayerState, path: &[&str]) -> Vec<String> {
    match ext_get(state, path) {
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// 把旧路径的值（整体）搬到 `dnExt` 下的新路径，再删除旧键。
fn move_value(state: &mut PlayerState, from: &[&str], to: &[&str]) -> bool {
    let Some(value) = state.get(from) else {
        return false;
    };
    if ext_set(state, to, value).is_err() {
        return false;
    }
    match state.remove_value(from) {
        Ok(removed) => removed,
        Err(_) => false,
    }
}

/// 把某一批旧扩展键搬进 `dnExt`（幂等：旧键已不存在时什么都不做）。
///
/// 返回搬迁的键数，供 shard 打日志。必须在 WAL 重放**之前**执行（旧记录里的
/// battleStart/Finish 重放也会读写 `dnExt`，先迁移保证新旧记录落在同一处）。
pub fn migrate(state: &mut PlayerState) -> usize {
    let mut moved = 0usize;

    // 战斗凭证 / 最近一局 / 回放（battle 内核，campaignV2、quest、rune、悖论模拟共用）。
    if move_value(
        state,
        &["dungeon", "pendingBattle"],
        &["battle", "pendingBattle"],
    ) {
        moved += 1;
    }
    if move_value(state, &["dungeon", "lastBattle"], &["battle", "lastBattle"]) {
        moved += 1;
    }
    if move_value(state, &["dungeon", "battleReplays"], &["battle", "replays"]) {
        moved += 1;
    }
    // 危机合约 V1/V2 的战斗凭证。
    if move_value(
        state,
        &["crisis", "pendingBattle"],
        &["crisis", "v1Pending"],
    ) {
        moved += 1;
    }
    if move_value(
        state,
        &["crisisV2", "pendingBattle"],
        &["crisis", "v2Pending"],
    ) {
        moved += 1;
    }
    // 塔（tower）当前对局凭证。
    if move_value(
        state,
        &["tower", "current", "pendingBattle"],
        &["tower", "pending"],
    ) {
        moved += 1;
    }
    // 重构符文（recalRune）战斗上下文。
    if move_value(
        state,
        &["recalRune", "pendingBattle"],
        &["recalRune", "pending"],
    ) {
        moved += 1;
    }
    // 训练场（trainingGround）战斗凭证。
    if move_value(
        state,
        &["trainingGround", "pendingBattle"],
        &["trainingGround", "pending"],
    ) {
        moved += 1;
    }
    // 抽卡保底/每日免费计数：官方把这两类计数放账号侧，旧实现塞进 gacha 分区。
    if let Some(Value::Object(pools)) = state.get(&["gacha", "normal"]) {
        for pool_id in pools.keys() {
            let from = ["gacha", "normal", pool_id.as_str(), "nonHit"];
            let to = ["gacha", "normal", pool_id.as_str(), "nonHit"];
            if move_value(state, &from, &to) {
                moved += 1;
            }
        }
    }
    if let Some(Value::Object(pools)) = state.get(&["gacha", "limit"]) {
        for pool_id in pools.keys() {
            let from = ["gacha", "limit", pool_id.as_str(), "freeDay"];
            let to = ["gacha", "limit", pool_id.as_str(), "freeDay"];
            if move_value(state, &from, &to) {
                moved += 1;
            }
        }
    }
    // 建造界面私服扩展：预设队列名称/锁定、房间曾达最高等级。
    if move_value(
        state,
        &["building", "presetQueues"],
        &["building", "presetQueues"],
    ) {
        moved += 1;
    }
    if move_value(
        state,
        &["building", "maxLevelReached"],
        &["building", "maxLevelReached"],
    ) {
        moved += 1;
    }
    // 好友基建访问的每日计数（status.visitCredit*，旧实现塞进 status 分区）。
    for key in ["visitCreditDay", "visitCreditCount", "visitCreditIds"] {
        if move_value(state, &["status", key], &["meetingBoard", key]) {
            moved += 1;
        }
    }
    // 会客室当日接收计次（旧版塞在 building.rooms.MEETING.<slot>.clueReceiveCount；客户端契约里没有）。
    if let Some(Value::Object(meeting)) = state.get(&["building", "rooms", "MEETING"]) {
        for slot in meeting.keys() {
            let from = [
                "building",
                "rooms",
                "MEETING",
                slot.as_str(),
                "clueReceiveCount",
            ];
            let to = ["clue", "receiveCount", slot.as_str()];
            if move_value(state, &from, &to) {
                moved += 1;
            }
        }
    }
    // 招募刷新次数的旧兼容字段（旧版同时写 refreshCount 与 refreshStock）。
    if let Some(Value::Object(hire)) = state.get(&["building", "rooms", "HIRE"]) {
        for slot in hire.keys() {
            let from = ["building", "rooms", "HIRE", slot.as_str(), "refreshStock"];
            let to = ["building", "hireRefresh", slot.as_str()];
            if move_value(state, &from, &to) {
                moved += 1;
            }
        }
    }
    // 训练室时长上限（旧版塞在 building.rooms.TRAINING.<slot>.trainee.maxPoint）。
    if let Some(Value::Object(training)) = state.get(&["building", "rooms", "TRAINING"]) {
        for slot in training.keys() {
            let from = [
                "building",
                "rooms",
                "TRAINING",
                slot.as_str(),
                "trainee",
                "maxPoint",
            ];
            let to = ["building", "trainingMaxPoint", slot.as_str()];
            if move_value(state, &from, &to) {
                moved += 1;
            }
        }
    }
    // 干员信赖结算基准时间（旧版塞在 building.chars.<inst>.lastFavorAddTime）。
    if let Some(Value::Object(chars)) = state.get(&["building", "chars"]) {
        for inst in chars.keys() {
            let from = ["building", "chars", inst.as_str(), "lastFavorAddTime"];
            let to = ["building", "favor", inst.as_str()];
            if move_value(state, &from, &to) {
                moved += 1;
            }
        }
    }
    // 开放服务器每日刷新标记。
    if move_value(
        state,
        &["openServer", "openServerRefreshDay"],
        &["openServer", "refreshDay"],
    ) {
        moved += 1;
    }
    moved
}
