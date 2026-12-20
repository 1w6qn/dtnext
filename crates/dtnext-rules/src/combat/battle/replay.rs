use super::*;
use crate::act20side;

/// 回放按关卡保存在服务端分区 `dnExt.battle.replays[stageId]`。
pub const BATTLE_REPLAYS: &str = "replays";

pub use dtnext_rules_core::ext::LAST_BATTLE;

/// 用 battleStart 凭证把 battleId 映射回 stageId（优先在途凭证，其次最近一次开战记录）。
pub fn replay_stage_for_battle(state: &mut PlayerState, battle_id: &str) -> Option<String> {
    for key in [PENDING_BATTLE, LAST_BATTLE] {
        if state.get_str(&[EXT, "battle", key, "battleId"]).as_deref() != Some(battle_id) {
            continue;
        }
        return state.get_str(&[EXT, "battle", key, "stageId"]);
    }
    None
}

/// 写入回放并返回归属关卡；未知 battleId（凭证已过期/不属于本玩家）返回 None。
pub fn save_battle_replay(
    state: &mut PlayerState,
    battle_id: &str,
    replay: &str,
) -> Result<Option<String>, RuleError> {
    if replay.trim().is_empty() {
        return Err(RuleError::bad_request("无法保存空战斗录像"));
    }
    let Some(stage_id) = replay_stage_for_battle(state, battle_id) else {
        return Ok(None);
    };
    let pending = ext_get(state, &["battle", PENDING_BATTLE])
        .filter(|pending| pending["battleId"].as_str() == Some(battle_id));
    // 联锁和剿灭有独立的凭证/录像流程，不采用普通三星存档规则。
    if !crate::multiplayer::interlock::stage_belongs(&stage_id)
        && !stage_id.starts_with("camp_")
        && !pending.as_ref().is_some_and(|pending| {
            pending["settled"].as_i64() == Some(1)
                && pending["replaySaveEligible"].as_bool() == Some(true)
        })
    {
        return Ok(None);
    }
    archive::validate_save(state, &stage_id, replay)?;
    if crate::multiplayer::interlock::stage_belongs(&stage_id)
        && !crate::multiplayer::interlock::save_replay_setup(state, &stage_id, battle_id)?
    {
        return Ok(None);
    }
    if act20side::stage_belongs(&stage_id) {
        let parts = ext_get(state, &["battle", PENDING_BATTLE]).and_then(|pending| {
            (pending["battleId"].as_str() == Some(battle_id)).then(|| pending["cartParts"].clone())
        });
        if let Some(parts) = parts.filter(Value::is_array) {
            ext_set(state, &["act20side", "replayParts", &stage_id], parts)?;
        }
    }
    archive::record(state, &stage_id, battle_id, replay)?;
    write_replay(state, &stage_id, replay)?;
    if let Some(pending) = ext_get(state, &["battle", PENDING_BATTLE])
        .filter(|pending| pending.get("battleId").and_then(Value::as_str) == Some(battle_id))
    {
        crate::act12side::record_replay_charms(state, &stage_id, &pending)?;
        crate::act24side::record_replay(state, &stage_id, &pending)?;
    }
    crate::act17side::battle::save_replay(state, &stage_id, battle_id)?;
    Ok(Some(stage_id))
}

/// 读取回放（缺失/空 → 空串，与参考实现 `getBattleReplay` 缺省一致）。
pub fn load_battle_replay(state: &mut PlayerState, stage_id: &str) -> String {
    if state.get_i64(&[DUNGEON, "stages", stage_id, "hasBattleReplay"]) != Some(1) {
        return String::new();
    }
    state
        .get_str(&[EXT, "battle", BATTLE_REPLAYS, stage_id])
        .filter(|replay| !replay.trim().is_empty())
        .or_else(|| {
            state
                .get_str(&[DUNGEON, "battleReplays", stage_id])
                .filter(|replay| !replay.trim().is_empty())
        })
        .unwrap_or_default()
}

/// The campaign result comparison asks for the previous BattleLog when the
/// client sees a replay flag. An orphaned flag must not suppress the native
/// save panel; never invent a replay or discard a nonempty existing record.
pub(super) fn clear_missing_replay_flag(
    state: &mut PlayerState,
    stage_id: &str,
) -> Result<(), RuleError> {
    if state.dungeon_stage(stage_id, DungeonStageField::HasBattleReplay) == Some(1)
        && load_battle_replay(state, stage_id).is_empty()
    {
        state.set_dungeon_stage(stage_id, DungeonStageField::HasBattleReplay, 0)?;
    }
    Ok(())
}

impl crate::multiplayer::interlock::InterlockReplays for PlayerState {
    fn has_replay(&mut self, stage_id: &str) -> bool {
        !load_battle_replay(self, stage_id).is_empty()
    }

    fn retire_replay(&mut self, stage_id: &str) -> Result<(), RuleError> {
        archive::retire(self, stage_id)?;
        crate::ext::ext_remove(self, &["battle", BATTLE_REPLAYS, stage_id])?;
        Ok(())
    }
}

fn write_replay(state: &mut PlayerState, stage_id: &str, replay: &str) -> Result<(), RuleError> {
    state.set_value(
        &[EXT, "battle", BATTLE_REPLAYS, stage_id],
        Value::String(replay.to_string()),
    )?;
    // 官方字段：保存过回放的关卡在 dungeon.stages[id].hasBattleReplay 置 1（客户端据此显示「查看回放」）。
    // 只在关卡条目已存在时写（回放必然发生在一次战斗之后）。
    if state.get(&[DUNGEON, "stages", stage_id]).is_some() {
        state.set_dungeon_stage(stage_id, DungeonStageField::HasBattleReplay, 1)?;
    }
    Ok(())
}
