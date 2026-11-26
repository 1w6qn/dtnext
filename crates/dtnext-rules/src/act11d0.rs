use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::battle::{StandardBattleStage, COMPLETE_STATE};
use crate::{RewardBundle, RuleError};

pub mod fog;

pub(crate) const ORIGINAL: &str = "act11d0";
pub(crate) const RERUN: &str = "act5sre";
const RETRO: &str = "permanent_sidestory_4_Twilight_Of_Wolumonde";
const TYPE: &str = "TYPE_ACT9D0";
const COIN: &str = "act11d0_token_currency";
const RERUN_COIN: &str = "act11d0_token_currency_rep_1";

pub fn stage_belongs(stage_id: &str) -> bool {
    stage_id.starts_with("act11d0_")
}

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        let Some(activity) = package.record("activity_table", "BasicInfo", id) else {
            return false;
        };
        let end_field = if reward_period {
            "RewardEndTime"
        } else {
            "EndTime"
        };
        match (activity.i64("StartTime"), activity.i64(end_field)) {
            (Some(start), Some(end)) => start > 0 && (start..=end).contains(&now),
            _ => false,
        }
    })
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    edition_at(package, now, false)
}

pub fn missions_available(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some()
}

pub(crate) fn retro_stage(package: &Package, stage_id: &str, now: i64) -> bool {
    stage_belongs(stage_id)
        && package
            .record("retro_table", "RetroActList", RETRO)
            .and_then(|record| record.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
}

pub(crate) fn stage_open(package: &Package, stage_id: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage_id) {
        return None;
    }
    if let Some(edition) = active_id(package, now) {
        let zone = package
            .record("stage_table", "Stages", stage_id)
            .and_then(|stage| stage.str("ZoneId"))
            .and_then(|zone| {
                zone.strip_prefix(RERUN)
                    .or_else(|| zone.strip_prefix(ORIGINAL))
            });
        let open = zone
            .and_then(|zone| {
                package.record("zone_table", "ZoneValidInfo", &format!("{edition}{zone}"))
            })
            .is_some_and(|range| {
                let start = range.i64("StartTs").unwrap_or(i64::MAX);
                let end = range.i64("EndTs").unwrap_or(i64::MIN);
                (start..=end).contains(&now)
            });
        return Some(open);
    }
    Some(retro_stage(package, stage_id, now))
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> bool {
    if !stage_belongs(stage_id) {
        return true;
    }
    if retro_stage(package, stage_id, now) {
        return matches!(
            state.get(&["retro", "block", RETRO, "open"]),
            Some(Value::Bool(true))
        ) || state.get_i64(&["retro", "block", RETRO, "open"]) == Some(1);
    }
    fog::require_unlocked(state, package, stage_id, now).is_ok()
}

/// 活动开启、复刻继承进度或区域分期开放时，已满足前置的入口可能没有新的通关事件。
pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if active_id(package, now).is_none() {
        return Ok(());
    }
    for id in ["act11d0_st01", "act11d0_ex01", "act11d0_mo01"] {
        let path = ["dungeon", "stages", id];
        if state.contains(&path) || stage_open(package, id, now) != Some(true) {
            continue;
        }
        if let Some(stage) = crate::battle::resolve_stage_at(package, id, now) {
            if crate::battle::stage_conditions_satisfied(state, &stage.unlock_conditions) {
                state.set_value(&path, crate::battle::default_stage_state(id))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let (edition, shop) = match reward.id.as_str() {
        COIN => (ORIGINAL, "shop_act11d0"),
        RERUN_COIN => (RERUN, "shop_act5sre"),
        _ => return Ok(false),
    };
    let shop_coin = ["tshop", shop, "coin"];
    let act_coin = ["activity", TYPE, edition, "actCoin"];
    let balance = state
        .get_i64(&shop_coin)
        .or_else(|| state.get_i64(&act_coin))
        .unwrap_or(0);
    let next = balance.saturating_add(reward.count);
    state.set_i64(&shop_coin, next)?;
    state.set_i64(&act_coin, next)?;
    Ok(true)
}

pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    let entries = package
        .record("replicate_table", "Replications", RERUN)
        .and_then(|replication| replication.list("ReplicateList"))
        .ok_or_else(|| RuleError::internal("缺少沃伦姆德复刻家具转换表"))?;
    let (entry, item) = (0..entries.len())
        .filter_map(|index| {
            let entry = entries.table(index)?;
            Some((entry, entry.table("Item")?))
        })
        .find(|(_, item)| item.str("Id") == Some(reward.id.as_str()))
        .ok_or_else(|| RuleError::internal("缺少沃伦姆德复刻家具转换定义"))?;
    let valid = 1..=i64::from(i32::MAX);
    let limit = item
        .i64("Count")
        .filter(|count| valid.contains(count))
        .ok_or_else(|| RuleError::internal("沃伦姆德复刻家具数量上限无效"))?;
    let owned = state
        .get_i64(&["building", "furniture", &reward.id, "count"])
        .unwrap_or(0)
        .max(0);
    // 先补足活动限定家具，重复取得的部分逐件换为情报凭证。
    let furniture = reward.count.min((limit - owned).max(0));
    let duplicates = reward.count - furniture;
    let mut rewards = Vec::with_capacity(2);
    if furniture > 0 {
        rewards.push(RewardBundle::new(reward.id.clone(), furniture, "FURN"));
    }
    if duplicates > 0 {
        let vouchers = entry
            .table("ReplicateTokenItem")
            .filter(|token| {
                token.str("Id") == Some("REP_COIN")
                    && token
                        .i64("Type")
                        .and_then(|value| package.enum_name(crate::item::ITEM_TYPE_ENUM, value))
                        == Some("REP_COIN")
            })
            .and_then(|token| token.i64("Count"))
            .and_then(|count| count.checked_mul(duplicates))
            .filter(|count| valid.contains(count))
            .ok_or_else(|| RuleError::internal("沃伦姆德复刻家具转换数量无效"))?;
        rewards.push(RewardBundle::new("REP_COIN", vouchers, "REP_COIN"));
    }
    Ok(rewards)
}

/// 旧版 StageDropInfo 仅保留物品和展示档位，数量来自首开与复刻的关卡记录。
pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix("act11d0_") else {
        return;
    };
    first.retain(|reward| !matches!(reward.id.as_str(), COIN | RERUN_COIN));
    normal.retain(|reward| !matches!(reward.id.as_str(), COIN | RERUN_COIN));
    let Some(edition) = active_id(package, started_at) else {
        return;
    };
    let coin = if edition == ORIGINAL {
        COIN
    } else {
        RERUN_COIN
    };
    let story_battle = matches!(
        suffix,
        "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08"
    );
    if story_battle {
        let count = if rank >= COMPLETE_STATE {
            stage.ap_cost
        } else {
            stage.ap_cost / 2
        };
        normal.push(RewardBundle::new(coin, count, "ACTIVITY_COIN"));
    }
    let count = match suffix {
        "01" | "02" => 20,
        "03" | "04" => 30,
        "05" | "06" | "s01" | "s02" => 40,
        "07" | "08" => 50,
        "s01#f#" => 60,
        "s02#f#" => 120,
        "ex01" | "ex02" | "ex03" => {
            if edition == ORIGINAL {
                60
            } else {
                20
            }
        }
        "ex04" | "ex05" | "ex06" => {
            if edition == ORIGINAL {
                80
            } else {
                30
            }
        }
        "ex07" | "ex08" => {
            if edition == ORIGINAL {
                100
            } else {
                40
            }
        }
        "mo01" => {
            if edition == ORIGINAL {
                200
            } else {
                100
            }
        }
        _ => return,
    };
    first.push(RewardBundle::new(coin, count, "ACTIVITY_COIN"));
}

pub(crate) fn favor_gain(
    package: &Package,
    stage: &str,
    started_at: i64,
    char_id: &str,
    base: i64,
) -> f64 {
    let boosted = stage_belongs(stage)
        && active_id(package, started_at).is_some()
        && matches!(
            char_id,
            "char_358_lisa" | "char_345_folnic" | "char_294_ayer" | "char_328_cammou"
        );
    base as f64 * if boosted { 1.5 } else { 1.0 }
}

#[derive(Default)]
pub(crate) struct TowerCaptures {
    pub ally: i64,
    pub enemy: i64,
    ally_to_enemy: i64,
}

impl TowerCaptures {
    pub(crate) fn held_by_ally(&self) -> bool {
        self.ally > self.ally_to_enemy
    }
}

/// 2020/2021 buff 模板按装置记录归属转换。装置以中立或敌方开局，期末归属可由净值求得。
pub(crate) fn tower_captures(info: &Value, tower: &str) -> Option<BTreeMap<u32, TowerCaptures>> {
    let mut towers = BTreeMap::<_, TowerCaptures>::new();
    for (key, value) in info.as_object()? {
        let mut parts = key.splitn(4, ',');
        if parts.next() != Some("DETAILED") || parts.next() != Some(tower) {
            continue;
        }
        let instance = parts
            .next()
            .and_then(|instance| instance.parse::<u32>().ok());
        let (Some(instance), Some(transition)) = (instance, parts.next()) else {
            continue;
        };
        if !matches!(
            transition,
            "neutral_to_ally" | "enemy_to_ally" | "neutral_to_enemy" | "ally_to_enemy"
        ) {
            continue;
        }
        let count = value
            .as_i64()
            .or_else(|| value.as_str()?.parse().ok())
            .filter(|&value| value >= 0)?;
        let entry = towers.entry(instance).or_default();
        match transition {
            "neutral_to_ally" | "enemy_to_ally" => entry.ally = entry.ally.saturating_add(count),
            "neutral_to_enemy" => entry.enemy = entry.enemy.saturating_add(count),
            "ally_to_enemy" => {
                entry.enemy = entry.enemy.saturating_add(count);
                entry.ally_to_enemy = entry.ally_to_enemy.saturating_add(count);
            }
            _ => unreachable!(),
        }
    }
    Some(towers)
}
