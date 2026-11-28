use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::RuleError;
use crate::battle::{self, COMPLETE_STATE, StandardBattleStage};
use crate::grant::RewardBundle;

pub const ORIGINAL: &str = "act25side";
pub const RERUN: &str = "act25sre";
pub const RETRO: &str = "permanent_sub_5_Lone_Trail";
pub(crate) const ENTRY_STAGE: &str = "main_01-10";
const STAGE_PREFIX: &str = "act25side_";
pub(super) const FAVOR_CHARACTERS: [&str; 4] = [
    "char_249_mlyss",
    "char_4027_heyak",
    "char_1031_slent2",
    "char_4006_melnte",
];

pub fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    let end_field = if reward_period {
        "RewardEndTime"
    } else {
        "EndTime"
    };
    [RERUN, ORIGINAL].into_iter().find(|id| {
        package
            .record("activity_table", "BasicInfo", id)
            .is_some_and(|row| {
                matches!((row.i64("StartTime"), row.i64(end_field)),
                    (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now))
            })
    })
}

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with(STAGE_PREFIX)
}

pub(crate) fn stage_clear(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage)
        && edition_at(package, now, false).is_none()
        && package
            .record("retro_table", "RetroActList", RETRO)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage) {
        return None;
    }
    let Some(edition) = edition_at(package, now, false) else {
        return Some(retro_stage(package, stage, now));
    };
    let open = package
        .record("stage_table", "Stages", stage)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| {
            zone.strip_prefix(ORIGINAL)
                .or_else(|| zone.strip_prefix(RERUN))
        })
        .and_then(|zone| package.record("zone_table", "ZoneValidInfo", &format!("{edition}{zone}")))
        .is_some_and(|row| {
            matches!((row.i64("StartTs"), row.i64("EndTs")),
                (Some(start), Some(end)) if (start..=end).contains(&now))
        });
    Some(open)
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    if !stage_belongs(stage) {
        return true;
    }
    if !stage_clear(state, ENTRY_STAGE) {
        return false;
    }
    if retro_stage(package, stage, now) {
        return state
            .get(&["retro", "block", RETRO, "open"])
            .is_some_and(|open| open == true || open == 1);
    }
    !is_fog_stage(stage) || state.contains(&["dungeon", "stages", stage])
}

pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for stage in [
        "act25side_st01",
        "act25side_ex01",
        "act25side_s01_a",
        "act25side_s01_b",
        "act25side_sp01",
        "act25side_sp02",
    ] {
        let path = ["dungeon", "stages", stage];
        if !state.contains(&path)
            && stage_open(package, stage, now) == Some(true)
            && player_stage_open(state, package, stage, now)
            && battle::resolve_stage_at(package, stage, now).is_some_and(|stage| {
                battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.set_value(&path, battle::default_stage_state(stage))?;
        }
    }
    Ok(())
}

fn fog_index(stage: &str) -> Option<&'static str> {
    match stage {
        "act25side_sp01" => Some("01"),
        "act25side_sp02" => Some("02"),
        _ => None,
    }
}

pub fn is_fog_stage(stage: &str) -> bool {
    fog_index(stage).is_some()
}

pub fn unlock_fog(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> Result<(), RuleError> {
    let index = fog_index(stage).ok_or_else(|| RuleError::bad_request("未知的秘密区块关卡"))?;
    let edition = edition_at(package, now, false)
        .filter(|_| {
            stage_open(package, stage, now) == Some(true) && stage_clear(state, ENTRY_STAGE)
        })
        .ok_or_else(|| RuleError::bad_request("孤星秘密区块未开放"))?;
    let row = package
        .record(
            "stage_table",
            "StageFogInfo",
            &format!("{edition}_lock{index}"),
        )
        .filter(|row| row.str("StageId") == Some(stage))
        .ok_or_else(|| RuleError::internal("孤星秘密区块配置缺失"))?;
    let path = ["dungeon", "stages", stage];
    if state.contains(&path) {
        return Ok(());
    }
    let required = row
        .str("PreposedStageId")
        .ok_or_else(|| RuleError::internal("孤星秘密区块前置缺失"))?;
    if !stage_clear(state, required) {
        return Err(RuleError::bad_request("秘密区块的前置关卡尚未通关"));
    }
    let item = row
        .str("UnlockItemId")
        .ok_or_else(|| RuleError::internal("孤星秘密区块许可缺失"))?;
    let cost = row
        .i64("UnlockItemNum")
        .filter(|count| *count > 0)
        .ok_or_else(|| RuleError::internal("孤星秘密区块许可数量无效"))?;
    let balance = state.inventory_count(item);
    if balance < cost {
        return Err(RuleError::bad_request("特殊作战许可不足"));
    }
    state.set_i64(&["inventory", item], balance - cost)?;
    state.set_value(&path, battle::default_stage_state(stage))?;
    Ok(())
}

pub(crate) fn coin(edition: &str) -> Option<&'static str> {
    match edition {
        ORIGINAL => Some("act25side_token_fdrchips"),
        RERUN => Some("act25side_token_fdrchips_rep_1"),
        _ => None,
    }
}

pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
    if !stage_belongs(&stage.stage_id) {
        return;
    }
    if edition_at(package, now, false) == Some(ORIGINAL) {
        if let Some(suffix) = stage.zone_id.strip_prefix(RERUN) {
            stage.zone_id = format!("{ORIGINAL}{suffix}");
        }
        // 首开突袭关失败返还、通关信赖均按理智消耗的一半计算。
        if stage.stage_id.ends_with("#f#") {
            stage.ap_fail_return = stage.ap_cost / 2;
            stage.pass_favor = stage.ap_cost / 2;
        }
    }
    if is_fog_stage(&stage.stage_id) {
        for reward in &mut stage.first_rewards {
            reward.count = match reward.id.as_str() {
                "4001" => 20_000,
                "2003" => 10,
                _ => reward.count,
            };
        }
    }
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix(STAGE_PREFIX) else {
        return;
    };
    let is_currency = |reward: &RewardBundle| {
        [ORIGINAL, RERUN]
            .into_iter()
            .any(|edition| coin(edition) == Some(reward.id.as_str()))
    };
    first.retain(|reward| !is_currency(reward));
    normal.retain(|reward| !is_currency(reward));
    let Some(currency) = edition_at(package, started_at, false).and_then(coin) else {
        return;
    };
    // StageDropInfo 只保留掉落类别，首通数量采用两期相同的关卡报酬。
    let first_clear = match suffix {
        "01" | "02" | "03" => 30,
        "04" | "05" | "ex01" | "ex02" | "s01_a" | "s01_b" => 40,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s02_a" | "s02_b" => 60,
        "08" | "09" | "10" | "ex07" | "ex08" | "s03_a" | "s03_b" | "s04" => 80,
        _ => return,
    };
    first.push(RewardBundle::new(currency, first_clear, "ACTIVITY_ITEM"));
    if suffix.len() == 2 && rank >= 2 {
        let count = if rank >= COMPLETE_STATE {
            stage.ap_cost
        } else {
            stage.ap_cost / 2
        };
        normal.push(RewardBundle::new(currency, count, "ACTIVITY_ITEM"));
    }
}

pub(crate) fn favor_bonus(package: &Package, started_at: i64, char_id: &str) -> bool {
    edition_at(package, started_at, false).is_some() && FAVOR_CHARACTERS.contains(&char_id)
}
