use dtnext_rules_core::ext::ext_set;
use dtnext_state::PlayerState;
use serde_json::Value;

fn move_to_extension(state: &mut PlayerState, from: &[&str], to: &[&str]) -> bool {
    let Some(value) = state.get(from) else {
        return false;
    };
    if ext_set(state, to, value).is_err() {
        return false;
    }
    state.remove_value(from).unwrap_or(false)
}

pub fn migrate_extensions(state: &mut PlayerState) -> usize {
    let mut moved = 0usize;

    if move_to_extension(
        state,
        &["dungeon", "pendingBattle"],
        &["battle", "pendingBattle"],
    ) {
        moved += 1;
    }
    if move_to_extension(state, &["dungeon", "lastBattle"], &["battle", "lastBattle"]) {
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
    if move_to_extension(
        state,
        &["crisis", "pendingBattle"],
        &["crisis", "v1Pending"],
    ) {
        moved += 1;
    }
    if move_to_extension(
        state,
        &["crisisV2", "pendingBattle"],
        &["crisis", "v2Pending"],
    ) {
        moved += 1;
    }
    if move_to_extension(
        state,
        &["tower", "current", "pendingBattle"],
        &["tower", "pending"],
    ) {
        moved += 1;
    }
    if move_to_extension(
        state,
        &["recalRune", "pendingBattle"],
        &["recalRune", "pending"],
    ) {
        moved += 1;
    }
    if move_to_extension(
        state,
        &["trainingGround", "pendingBattle"],
        &["trainingGround", "pending"],
    ) {
        moved += 1;
    }
    // 保底和每日免费计数属于账号侧数据，不能继续下发。
    if let Some(Value::Object(pools)) = state.get(&["gacha", "normal"]) {
        for pool_id in pools.keys() {
            let path = ["gacha", "normal", pool_id.as_str(), "nonHit"];
            if move_to_extension(state, &path, &path) {
                moved += 1;
            }
        }
    }
    if let Some(Value::Object(pools)) = state.get(&["gacha", "limit"]) {
        for pool_id in pools.keys() {
            let path = ["gacha", "limit", pool_id.as_str(), "freeDay"];
            if move_to_extension(state, &path, &path) {
                moved += 1;
            }
        }
    }
    if move_to_extension(
        state,
        &["building", "presetQueues"],
        &["building", "presetQueues"],
    ) {
        moved += 1;
    }
    if move_to_extension(
        state,
        &["building", "maxLevelReached"],
        &["building", "maxLevelReached"],
    ) {
        moved += 1;
    }
    for key in ["visitCreditDay", "visitCreditCount", "visitCreditIds"] {
        if move_to_extension(state, &["status", key], &["meetingBoard", key]) {
            moved += 1;
        }
    }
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
            if move_to_extension(state, &from, &to) {
                moved += 1;
            }
        }
    }
    // 招募刷新次数的旧兼容字段（旧版同时写 refreshCount 与 refreshStock）。
    if let Some(Value::Object(hire)) = state.get(&["building", "rooms", "HIRE"]) {
        for slot in hire.keys() {
            let from = ["building", "rooms", "HIRE", slot.as_str(), "refreshStock"];
            let to = ["building", "hireRefresh", slot.as_str()];
            if move_to_extension(state, &from, &to) {
                moved += 1;
            }
        }
    }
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
            if move_to_extension(state, &from, &to) {
                moved += 1;
            }
        }
    }
    if let Some(Value::Object(chars)) = state.get(&["building", "chars"]) {
        for inst in chars.keys() {
            let from = ["building", "chars", inst.as_str(), "lastFavorAddTime"];
            let to = ["building", "favor", inst.as_str()];
            if move_to_extension(state, &from, &to) {
                moved += 1;
            }
        }
    }
    if move_to_extension(
        state,
        &["openServer", "openServerRefreshDay"],
        &["openServer", "refreshDay"],
    ) {
        moved += 1;
    }
    moved
}
