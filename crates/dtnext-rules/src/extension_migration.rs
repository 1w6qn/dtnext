use dtnext_rules_core::ext::ext_set;
use dtnext_state::PlayerState;
use serde_json::Value;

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

/// 将业务分区中的旧扩展键移入 `dnExt`，返回本次迁移的键数。
pub fn migrate_extensions(state: &mut PlayerState) -> usize {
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
    if let Some(Value::Object(legacy)) = state.get(&["dungeon", "battleReplays"]) {
        // 混合档逐关迁移。已带开战身份的代理槽不能被旧整表替换。
        let mut complete = true;
        for (stage, raw) in legacy {
            let Some(encoded) = raw.as_str().filter(|s| !s.trim().is_empty()) else { continue };
            if crate::battle::archive::migrate_legacy(state, &stage, encoded).is_err() {
                complete = false;
                break;
            }
        }
        if complete && state.remove_value(&["dungeon", "battleReplays"]).unwrap_or(false) {
            moved += 1;
        }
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
