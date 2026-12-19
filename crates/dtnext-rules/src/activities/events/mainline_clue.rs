//! 七周年主线线索（`/mainlineClue/unlockClue`、`readClue`、`getRewards`）。
//!
//! `activity_table.Anniv7thData` 定义终端入口、线索条件和奖励档。达成条件的线索
//! 先记为 LOCK，玩家在终端解锁后才计入奖励进度。阅读只确认已解锁的线索。

use std::collections::BTreeSet;

use dtnext_data::{Package, Record};
use dtnext_rules_core::stage::{STAGE_TABLE, STAGES_CONTAINER};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_rules_core::medal::stat_number;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use dtnext_rules_core::stage::{COMPLETE_STATE, FAIL_STATE};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::rewards::RewardGrants;
use crate::{GrantedItem, RuleError};

pub use dtnext_rules_core::tables::{ACTIVITY_TABLE, ACTIVITY_CLASS as ACTIVITY_ROOT_CLASS};
pub const ANNIV7TH_FIELD: &str = "Anniv7thData";

const TERMINAL_UNLOCK: &[&str] = &["mainline", "clue", "unlock"];
const CLUE_LOCK: i64 = 1;
const CLUE_UNLOCK: i64 = 2;
const LEAKS_CLEARED: &[&str] = &["mainlineClue", "leaksCleared"];
const AFFECTED_ENEMIES_DEFEATED: &[&str] = &["mainlineClue", "affectedEnemiesDefeated"];

fn config(package: &Package) -> Option<Record<'_>> {
    package
        .root_record(ACTIVITY_TABLE, ACTIVITY_ROOT_CLASS)?
        .table(ANNIV7TH_FIELD)
}

fn clues(data: Record<'_>) -> impl Iterator<Item = Record<'_>> {
    data.list("ClueData")
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)?.table("Value")))
}

fn unlock_stage(data: Record<'_>) -> Option<&str> {
    data.table("ConstData")?.str("UnlockStageId")
}

fn stage_zone<'a>(package: &'a Package, stage_id: &str) -> Option<&'a str> {
    package
        .record(STAGE_TABLE, STAGES_CONTAINER, stage_id)?
        .str("ZoneId")
}

fn terminal_unlocked(state: &mut PlayerState) -> bool {
    state.get(TERMINAL_UNLOCK).and_then(|value| value.as_bool()) == Some(true)
}

fn stage_rank(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
}

fn required_count(desc: &str, prefix: &str, suffix: &str) -> Option<i64> {
    desc.strip_prefix(prefix)
        .and_then(|text| text.strip_suffix(suffix))?
        .parse::<i64>()
        .ok()
}

/// 从通关记录恢复终端入口和已达成的线索，供作战结算与登录同步共用。
pub fn refresh(state: &mut PlayerState, package: &Package) -> Result<(), RuleError> {
    let Some(data) = config(package) else {
        return Ok(());
    };
    let Some(gate) = unlock_stage(data) else {
        return Ok(());
    };
    let Some(zone) = stage_zone(package, gate) else {
        return Ok(());
    };
    if !terminal_unlocked(state) {
        if stage_rank(state, gate) <= FAIL_STATE {
            return Ok(());
        }
        if state.get(&["mainline", "clue"]).is_none() {
            state.set_value(
                &["mainline", "clue"],
                json!({"unlock": true, "state": {}, "reward": {}}),
            )?;
        } else {
            state.set_value(TERMINAL_UNLOCK, Value::Bool(true))?;
        }
        crate::system_push::enqueue(state, "mainlineClueUnlock", json!({}))?;
    }

    let pending: Vec<_> = clues(data)
        .filter_map(|clue| {
            let id = clue.str("ClueId")?;
            let desc = clue.str("UnlockDesc")?;
            (state
                .get_i64(&["mainline", "clue", "state", id])
                .unwrap_or(0)
                == 0)
                .then_some((id, desc))
        })
        .collect();
    if pending.is_empty() {
        return Ok(());
    }

    // 线索表只提供显示编号。章节同时包含常规与险地 ID，要按 StageData.Code 对应。
    let cleared_codes: BTreeSet<_> = state
        .object_keys(&["dungeon", "stages"])
        .into_iter()
        .flatten()
        .filter(|id| stage_rank(state, id) >= COMPLETE_STATE)
        .filter_map(|id| package.record(STAGE_TABLE, STAGES_CONTAINER, &id))
        .filter(|stage| stage.str("ZoneId") == Some(zone))
        .filter_map(|stage| stage.str("Code"))
        .collect();
    let leaks = ext_get_i64(state, LEAKS_CLEARED).unwrap_or(0);
    let affected = ext_get_i64(state, AFFECTED_ENEMIES_DEFEATED).unwrap_or(0);
    for (id, desc) in pending {
        let stage_code = desc
            .strip_prefix("以完美作战通关")
            .or_else(|| desc.strip_prefix("以3星评价通关"));
        if stage_code.is_some_and(|code| cleared_codes.contains(code))
            || required_count(desc, "消除", "个泄漏源").is_some_and(|n| leaks >= n)
            || required_count(desc, "累计击败", "个受到泄漏源影响的敌人")
                .is_some_and(|n| affected >= n)
        {
            state.set_i64(&["mainline", "clue", "state", id], CLUE_LOCK)?;
        }
    }
    Ok(())
}

/// 内容资源的 LogExtraBattleInfo SIMPLE 键包含记录对象标识和事件名。
fn battle_count(extra: &Value, event: &str) -> i64 {
    extra
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| {
            key.strip_prefix("SIMPLE,")
                .and_then(|key| key.split_once(','))
                .is_some_and(|(_, name)| name == event)
        })
        .map(|(_, value)| stat_number(Some(value)).max(0))
        .fold(0, i64::saturating_add)
}

fn record_battle_extra(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    extra: &Value,
) -> Result<(), RuleError> {
    let Some(data) = config(package) else {
        return Ok(());
    };
    let Some(zone) = unlock_stage(data).and_then(|gate| stage_zone(package, gate)) else {
        return Ok(());
    };
    if stage_zone(package, stage_id) != Some(zone) {
        return Ok(());
    }
    for (path, event, prefix, suffix) in [
        (LEAKS_CLEARED, "kill_murad", "消除", "个泄漏源"),
        (
            AFFECTED_ENEMIES_DEFEATED,
            "kill_murad_polluted",
            "累计击败",
            "个受到泄漏源影响的敌人",
        ),
    ] {
        let count = battle_count(extra, event);
        if count > 0 {
            // 导入档只含线索状态。第一次计数从已达成档位的下限开始。
            let previous = ext_get_i64(state, path).unwrap_or_else(|| {
                clues(data)
                    .filter_map(|clue| {
                        let id = clue.str("ClueId")?;
                        let visible = state
                            .get_i64(&["mainline", "clue", "state", id])
                            .unwrap_or(0);
                        (visible >= CLUE_LOCK)
                            .then(|| required_count(clue.str("UnlockDesc")?, prefix, suffix))
                            .flatten()
                    })
                    .max()
                    .unwrap_or(0)
            });
            ext_set_i64(state, path, previous.saturating_add(count))?;
        }
    }
    refresh(state, package)
}

/// 主线作战胜利后累计战报统计，并刷新达到条件的线索。
pub(crate) fn record_battle(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    report: &Value,
) -> Result<(), RuleError> {
    let extra = report
        .pointer("/battleData/stats/extraBattleInfo")
        .unwrap_or(&Value::Null);
    record_battle_extra(state, package, stage_id, extra)
}

fn clue_state(state: &mut PlayerState, package: &Package, clue_id: &str) -> Result<i64, RuleError> {
    if !config(package)
        .is_some_and(|data| clues(data).any(|clue| clue.str("ClueId") == Some(clue_id)))
    {
        return Err(RuleError::bad_request("未知线索"));
    }
    if !terminal_unlocked(state) {
        return Err(RuleError::bad_request("共享终端未解锁"));
    }
    Ok(state
        .get_i64(&["mainline", "clue", "state", clue_id])
        .unwrap_or(0))
}

pub fn unlock_mainline_clue(
    state: &mut PlayerState,
    package: &Package,
    clue_id: &str,
) -> Result<(), RuleError> {
    let clue_id = clue_id.trim();
    match clue_state(state, package, clue_id)? {
        CLUE_LOCK => {
            state.set_i64(&["mainline", "clue", "state", clue_id], CLUE_UNLOCK)?;
            if let Some(data) = config(package) {
                let group = clues(data)
                    .find(|clue| clue.str("ClueId") == Some(clue_id))
                    .and_then(|clue| clue.str("ClueGroupId"))
                    .filter(|group| !group.is_empty());
                if let Some(group) = group.filter(|group| clues(data)
                        .filter(|clue| clue.str("ClueGroupId") == Some(*group))
                        .filter_map(|clue| clue.str("ClueId"))
                        .all(|id| state.get_i64(&["mainline", "clue", "state", id]) == Some(CLUE_UNLOCK)))
                {
                    crate::system_push::enqueue(state, "mainlineClueGroupComplete",
                        json!({"clueGroupId":group}))?;
                }
            }
            Ok(())
        }
        CLUE_UNLOCK => Ok(()),
        _ => Err(RuleError::bad_request("尚未达成线索条件")),
    }
}

pub fn mark_mainline_clue_read(
    state: &mut PlayerState,
    package: &Package,
    clue_id: &str,
) -> Result<(), RuleError> {
    if clue_state(state, package, clue_id.trim())? == CLUE_UNLOCK {
        Ok(())
    } else {
        Err(RuleError::bad_request("线索未解锁"))
    }
}

/// 按已解锁线索数领取奖励档；`ids` 是奖励记录 id（`clueActivity_*`）。
pub fn claim_mainline_clue_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    record_ids: &[String],
) -> Result<Vec<GrantedItem>, RuleError> {
    if record_ids.is_empty() {
        return Ok(Vec::new());
    }
    let Some(data) = config(package) else {
        return Ok(Vec::new());
    };
    let Some(configs) = data.list("ClueRewardData") else {
        return Ok(Vec::new());
    };
    if !terminal_unlocked(state) {
        return Err(RuleError::bad_request("共享终端未解锁"));
    }
    let unlocked = clues(data)
        .filter_map(|clue| clue.str("ClueId"))
        .filter(|id| state.get_i64(&["mainline", "clue", "state", id]) == Some(CLUE_UNLOCK))
        .count() as i64;
    let mut prepared = state.fork();
    let mut items = Vec::new();
    let mut changed = false;
    let mut seen = BTreeSet::new();
    for record_id in record_ids {
        if record_id.is_empty() || !seen.insert(record_id.as_str()) {
            continue;
        }
        let mut found = None;
        for index in 0..configs.len() {
            let Some(config) = configs.table(index) else {
                continue;
            };
            if config.str("ClueRecordId") == Some(record_id.as_str()) {
                found = Some(config);
                break;
            }
        }
        let Some(config) = found else {
            continue;
        };
        if !config
            .i64("ClueRecord")
            .is_some_and(|required| unlocked >= required)
        {
            continue;
        }
        let reward_path = ["mainline", "clue", "reward", record_id.as_str()];
        if prepared.get_i64(&reward_path).unwrap_or(0) != 0 {
            continue;
        }
        prepared.set_i64(&reward_path, 1)?;
        changed = true;
        if let Some(rewards) = config.list("Rewards") {
            let bundles = RewardBundle::from_list(package, rewards);
            if !bundles.is_empty() {
                items.extend(prepared.grant_rewards(package, now, &bundles)?);
            }
        }
    }
    if changed {
        *state = prepared;
    }
    Ok(items)
}

/// Settle only clues that the authored template has already earned, through
/// the same unlock and reward commands available in the client.
pub(crate) fn settle_authored_template(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let notices = crate::system_push::RequestNotices::capture(state);
    settle_eligible_clues(state, package, now)?;
    // These are the seed's own historical notices, not a player's new events.
    notices.take(state)?;
    Ok(())
}

/// Claim only legitimately available clues through their ordinary commands.
pub(crate) fn settle_eligible_clues(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(usize, usize), RuleError> {
    let Some(data) = config(package) else { return Ok((0, 0)); };
    let mut staged = state.fork();
    let before_unlocks = unlocked_clue_count(&mut staged);
    refresh(&mut staged, package)?;
    if !terminal_unlocked(&mut staged) { return Ok((0, 0)); }

    let eligible: Vec<_> = clues(data)
        .filter_map(|row| row.str("ClueId"))
        .filter(|id| staged.get_i64(&["mainline", "clue", "state", id]) == Some(CLUE_LOCK))
        .collect();
    for id in eligible {
        unlock_mainline_clue(&mut staged, package, id)?;
    }
    let rewards: Vec<_> = data.list("ClueRewardData").into_iter()
        .flat_map(|rows| (0..rows.len()).filter_map(move |i| rows.table(i)))
        .filter_map(|row| row.str("ClueRecordId").map(str::to_owned))
        .collect();
    let pending: Vec<_> = rewards.into_iter().filter(|id| {
        staged.get_i64(&["mainline", "clue", "reward", id]).unwrap_or(0) == 0
    }).collect();
    claim_mainline_clue_rewards(&mut staged, package, now, &pending)?;
    let claims = pending.into_iter().filter(|id| {
        staged.get_i64(&["mainline", "clue", "reward", id]) == Some(1)
    }).count();
    let unlocks = unlocked_clue_count(&mut staged).saturating_sub(before_unlocks).max(0) as usize;
    if unlocks > 0 || claims > 0 { *state = staged; }
    Ok((unlocks, claims))
}

/// 当前已解锁线索数（供响应/调试复用）。
pub fn unlocked_clue_count(state: &mut PlayerState) -> i64 {
    if !terminal_unlocked(state) {
        return 0;
    }
    state
        .get(&["mainline", "clue", "state"])
        .and_then(|value| value.as_object().cloned())
        .map(|map| {
            map.values()
                .filter(|value| value.as_i64() == Some(CLUE_UNLOCK))
                .count() as i64
        })
        .unwrap_or(0)
}
