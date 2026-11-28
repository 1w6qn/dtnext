use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{edition_at, FAVOR_CHARACTERS, MAIN_ENTRY, ORIGINAL, RERUN};
use crate::act32side::TrapUnlock;
use crate::battle::{self, StandardBattleStage, COMPLETE_STATE};
use crate::{RewardBundle, RuleError};

pub const RETRO: &str = "permanent_sidestory_35_Ratracing_Our_Steps";
pub const TRAP_DOMAIN: &str = "template_trap_46side";
const PREFIX: &str = "act46side_";
const ORIGINAL_COIN: &str = "act46side_token_detector";
const RERUN_COIN: &str = "act46side_token_detector_rep_1";
const DOMAIN: &[&str] = &["templateTrap", "domains", TRAP_DOMAIN];
const TRAP_UNLOCKS: [(&str, &str); 3] = [
    ("act46side_trap_unlock_1", "act46side_02"),
    ("act46side_trap_unlock_2", "act46side_04"),
    ("act46side_trap_unlock_3", "act46side_07"),
];

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with(PREFIX)
}

fn cleared(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
}

pub(crate) fn entry_unlocked(state: &mut PlayerState) -> bool {
    cleared(state, MAIN_ENTRY)
}

fn archive(package: &Package, now: i64) -> Option<Record<'_>> {
    package
        .record("retro_table", "RetroActList", RETRO)
        .filter(|row| {
            row.i64("StartTime")
                .is_some_and(|start| start > 0 && now >= start)
        })
}

pub(crate) fn carry_archive_unlock(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let path = ["retro", "block", RETRO, "open"];
    if archive(package, now).is_none() || !entry_unlocked(state) || crate::retro::flag(state, &path)
    {
        return Ok(());
    }
    let participated = state
        .object_keys(&["dungeon", "stages"])
        .unwrap_or_default()
        .iter()
        .filter(|id| stage_belongs(id))
        .any(|id| {
            state
                .get_i64(&["dungeon", "stages", id, "state"])
                .is_some_and(|status| status >= 1)
                && package.record("retro_table", "StageList", id).is_some()
        });
    if participated {
        state.set_value(&["retro", "block", RETRO, "locked"], json!(false))?;
        state.set_value(&path, json!(true))?;
    }
    Ok(())
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage)
        && edition_at(package, now, false).is_none()
        && archive(package, now).is_some()
        && package.record("retro_table", "StageList", stage).is_some()
        && package
            .record("retro_table", "StageValidInfo", stage)
            .is_some_and(|row| {
                matches!((row.i64("StartTs"), row.i64("EndTs")),
                (Some(start), Some(end)) if start > 0 && now >= start && (end < 0 || now <= end))
            })
}

fn zone_suffix(zone: &str) -> Option<&str> {
    zone.strip_prefix(ORIGINAL)
        .or_else(|| zone.strip_prefix(RERUN))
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
        .and_then(zone_suffix)
        .and_then(|suffix| {
            package.record("zone_table", "ZoneValidInfo", &format!("{edition}{suffix}"))
        })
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
    !stage_belongs(stage)
        || (entry_unlocked(state)
            && (!retro_stage(package, stage, now)
                || crate::retro::flag(state, &["retro", "block", RETRO, "open"])))
}

pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for stage_id in ["act46side_st01", "act46side_ex01", "act46side_s01"] {
        let path = ["dungeon", "stages", stage_id];
        if !state.contains(&path)
            && stage_open(package, stage_id, now) == Some(true)
            && player_stage_open(state, package, stage_id, now)
            && battle::resolve_stage_at(package, stage_id, now).is_some_and(|stage| {
                battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.set_value(&path, battle::default_stage_state(stage_id))?;
        }
    }
    Ok(())
}

pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
    if stage_belongs(&stage.stage_id) {
        if let Some((edition, suffix)) =
            edition_at(package, now, false).zip(zone_suffix(&stage.zone_id))
        {
            stage.zone_id = format!("{edition}{suffix}");
        }
    }
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    stage_belongs(stage)
        && edition_at(package, started_at, false).is_some()
        && FAVOR_CHARACTERS.contains(&char_id)
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix(PREFIX) else {
        return;
    };
    let keep = |reward: &RewardBundle| !matches!(reward.id.as_str(), ORIGINAL_COIN | RERUN_COIN);
    first.retain(keep);
    normal.retain(keep);
    let coin = match edition_at(package, started_at, false) {
        Some(ORIGINAL) => ORIGINAL_COIN,
        Some(RERUN) => RERUN_COIN,
        _ => return,
    };
    // 两期关卡的探测器数量见 PRTS，内容包的 DisplayDetailRewards 仅存掉落种类。
    let count = match suffix {
        "01" | "02" | "03" => 30,
        "04" | "05" | "ex01" | "ex02" => 40,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s01" | "s02" => 60,
        "08" | "09" | "10" | "ex07" | "ex08" | "s03" | "s04" => 80,
        "s05" => 100,
        _ => return,
    };
    first.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    if matches!(
        suffix,
        "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08" | "09"
    ) && rank >= 2
    {
        let count = if rank == COMPLETE_STATE {
            stage.ap_cost
        } else {
            stage.ap_cost / 2
        };
        normal.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    }
}

fn trap_config<'a>(state: &mut PlayerState, package: &'a Package, now: i64) -> Option<Record<'a>> {
    if !entry_unlocked(state) {
        return None;
    }
    let domain = if let Some(edition) = edition_at(package, now, false) {
        package
            .record("activity_table", "BasicInfo", edition)?
            .str("TrapDomainId")?
    } else {
        if !crate::retro::flag(state, &["retro", "block", RETRO, "open"]) {
            return None;
        }
        archive(package, now)?.str("TrapDomainId")?
    };
    (domain == TRAP_DOMAIN).then_some(())?;
    package.record("activity_table", "ActivityTraps", domain)
}

fn trap_count(domain: &Value, trap: &str) -> i64 {
    domain["traps"][trap]["count"].as_i64().unwrap_or(0)
}

pub(crate) fn refresh_traps(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<TrapUnlock>, RuleError> {
    let Some(config) = trap_config(state, package, now) else {
        return Ok(Vec::new());
    };
    let Some(missions) = package
        .record("activity_table", "ActivityTrapMissions", TRAP_DOMAIN)
        .and_then(|row| row.list("TrapMissions"))
    else {
        return Ok(Vec::new());
    };
    let Some(traps) = config.list("TemplateTraps") else {
        return Ok(Vec::new());
    };
    let current = state.get(DOMAIN);
    let mut next = current
        .clone()
        .filter(|value| !value.is_null())
        .unwrap_or_else(|| json!({"squad": [], "traps": {}}));
    let has_trap = next["traps"].as_object().is_some_and(|traps| {
        traps
            .values()
            .any(|trap| trap["count"].as_i64().is_some_and(|count| count > 0))
    });
    let mut unlocks = Vec::new();
    for (mission, stage) in TRAP_UNLOCKS {
        if !cleared(state, stage) {
            continue;
        }
        let Some(rewards) = (0..missions.len())
            .filter_map(|index| missions.table(index))
            .find(|row| row.str("Key") == Some(mission))
            .and_then(|row| row.table("Value"))
            .and_then(|row| row.list("Rewards"))
        else {
            continue;
        };
        for reward in (0..rewards.len()).filter_map(|index| rewards.table(index)) {
            let Some((id, count)) = reward.str("Id").zip(reward.i64("Count")) else {
                continue;
            };
            if count <= 0
                || trap_count(&next, id) > 0
                || !(0..traps.len())
                    .filter_map(|index| traps.table(index))
                    .any(|row| row.str("Key") == Some(id))
            {
                continue;
            }
            next["traps"]
                .as_object_mut()
                .ok_or_else(|| RuleError::internal("积雪清理系统装备存档结构无效"))?
                .insert(id.to_owned(), json!({"count": count}));
            unlocks.push(TrapUnlock {
                id: id.to_owned(),
                is_first: !has_trap && unlocks.is_empty(),
            });
        }
    }
    // 客户端在读到已装备的首项后才显示系统已解锁。
    if !next["squad"]
        .as_array()
        .and_then(|squad| squad.first())
        .and_then(Value::as_str)
        .is_some_and(|id| trap_count(&next, id) > 0)
    {
        if let Some(id) = (0..traps.len())
            .filter_map(|index| traps.table(index))
            .filter_map(|row| row.str("Key"))
            .find(|id| trap_count(&next, id) > 0)
        {
            next["squad"] = json!([id]);
        }
    }
    if current.as_ref() != Some(&next) {
        state.set_value(DOMAIN, next)?;
    }
    Ok(unlocks)
}

pub(crate) fn record_trap_clear(
    state: &mut PlayerState,
    package: &Package,
    started_at: i64,
    stage: &str,
) -> Result<Vec<TrapUnlock>, RuleError> {
    if TRAP_UNLOCKS
        .iter()
        .any(|(_, unlock_stage)| stage == *unlock_stage)
    {
        return refresh_traps(state, package, started_at);
    }
    Ok(Vec::new())
}

pub(crate) fn valid_trap_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    squad: &[String],
) -> bool {
    let Some(config) = trap_config(state, package, now) else {
        return false;
    };
    let Some(consts) = config.table("TrapConstData") else {
        return false;
    };
    let Some(maximum) = consts
        .i64("TrapMaximum")
        .and_then(|value| usize::try_from(value).ok())
    else {
        return false;
    };
    if squad.len() > maximum || (squad.is_empty() && consts.bool("MustSelectTrap") == Some(true)) {
        return false;
    }
    let Some(traps) = config.list("TemplateTraps") else {
        return false;
    };
    state.get(DOMAIN).is_some_and(|domain| {
        squad.iter().enumerate().all(|(index, id)| {
            !squad[..index].contains(id)
                && trap_count(&domain, id) > 0
                && (0..traps.len())
                    .filter_map(|index| traps.table(index))
                    .any(|row| row.str("Key") == Some(id))
        })
    })
}
