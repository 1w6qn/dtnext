use crate::battle::activity::{DropRound, Drops};
use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::window;
use crate::activities::shared::sidestory;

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
    window::edition_at(package, now, reward_period, [RERUN, ORIGINAL])
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    edition_at(package, now, false)
}

pub fn missions_available(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some()
}

pub(crate) fn retro_stage(package: &Package, stage_id: &str, now: i64) -> bool {
    stage_belongs(stage_id) && sidestory::archive_open(package, RETRO, now)
}

pub(crate) fn stage_open(package: &Package, stage_id: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage_id) {
        return None;
    }
    if let Some(edition) = active_id(package, now) {
        let zone = package
            .record(STAGE_TABLE, STAGES_CONTAINER, stage_id)
            .and_then(|stage| stage.str("ZoneId"))
            .and_then(|zone| sidestory::edition_suffix(zone, RERUN, ORIGINAL));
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
pub(crate) fn seed_stage_entries(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if active_id(package, now).is_none() {
        return Ok(());
    }
    sidestory::seed_stage_entries(
        state,
        package,
        now,
        ["act11d0_st01", "act11d0_ex01", "act11d0_mo01"],
        |_, id| stage_open(package, id, now) == Some(true),
    )
}

crate::activities::shared::currency::edition_shops! {
    grant_currency;
    [(ORIGINAL, "shop_act11d0", COIN), (RERUN, "shop_act5sre", RERUN_COIN)]
    => |state, id, shop, _item, gain| ShopCoin::new(shop, ["activity", TYPE, id, "coin"]).credit_mirrors(state, gain)
}

pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    dtnext_rules_core::reward::replicate_furniture(state, package, RERUN, reward)
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    let Some((_, edition, coin)) = drops.edition_currency(
        &stage.stage_id, "act11d0_", CURRENCIES, || active_id(package, started_at),
    ) else { return };
    crate::act9d0::append_coin_drops(
        &mut drops.first, &mut drops.normal, package, edition, &stage.stage_id, rank, coin, "ACTIVITY_COIN",
    );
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

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act11d0::{active_id, edition_at};

    pub(crate) struct WolumondeBattle<'a> {
        pub stage: &'a str,
        pub rank: i64,
        pub kills: i64,
        pub squad_size: usize,
        pub enemy_stats: &'a Value,
        pub extra_info: &'a Value,
    }

    fn event_target(meta: &MissionDef) -> i64 {
        match meta.template.as_str() {
            "EnemyKill" => meta
                .param
                .last()
                .and_then(|target| target.parse().ok())
                .unwrap_or(1),
            "StageWithEnemyKill" => param_at(meta, 1).parse().unwrap_or(1),
            "CompleteStageAct" | "CompleteStage" => param_at(meta, 2).parse().unwrap_or(1),
            _ => 1,
        }
    }

    pub(crate) fn inherited_diary(meta: &MissionDef) -> Option<String> {
        let number = meta.id.strip_prefix("5sreActivity_s")?;
        Some(format!("11D0Activity_s{number}"))
    }

    fn progress_value(state: &mut PlayerState, id: &str) -> i64 {
        progress_entries(state, ACTIVITY_MISSION_TYPE, id)
            .next()
            .map_or(0, |(_, value)| value.max(0))
    }

    pub(crate) fn unlocked(state: &mut PlayerState) -> bool {
        stage_cleared(state, "main_01-10")
    }

    pub fn refresh_wolumonde(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        let id = some_or!(edition_at(pkg, now, true), return Ok(()));
        if !unlocked(state) {
            return Ok(());
        }
        crate::act11d0::seed_stage_entries(state, pkg, now)?;
        for meta in activity_definitions(pkg, id, false) {
            let status = state_of(state, ACTIVITY_MISSION_TYPE, &meta.id);
            if status == MISSION_STATE_CLAIMED {
                continue;
            }
            let target = event_target(&meta).max(1);
            let mut value = progress_value(state, &meta.id);
            let mut next_status = MISSION_STATE_ACTIVE;
            if let Some(original) = inherited_diary(&meta) {
                if state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED {
                    next_status = MISSION_STATE_CLAIMED;
                    value = target;
                } else {
                    value = value.max(progress_value(state, &original));
                }
            }
            set_node(state, &meta, next_status, target, value)?;
        }
        Ok(())
    }

    fn stat_count(value: &Value) -> Option<i64> {
        value
            .as_i64()
            .or_else(|| value.as_str()?.parse().ok())
            .filter(|&value| value >= 0)
    }

    fn giant_kills(entries: &Value, enemies: &str) -> i64 {
        entries.array_items()
            .filter_map(|entry| {
                let key = entry.get("Key")?;
                let id = key.get("enemyId")?.as_str()?;
                if key.get("counterType")?.as_str()? != "HP_ZERO"
                    || !enemies.split('^').any(|enemy| enemy == id)
                {
                    return None;
                }
                stat_count(entry.get("Value")?)
            })
            .fold(0, i64::saturating_add)
    }

    fn increment(meta: &MissionDef, battle: &WolumondeBattle<'_>) -> i64 {
        let param_num = |index| param_at(meta, index).parse::<i64>().ok();
        match (meta.template.as_str(), param_at(meta, 0)) {
            ("CompleteAnyStage", "0") | ("CompleteStageAct", "1") => {
                let rank_index = if meta.template == "CompleteStageAct" {
                    3
                } else {
                    2
                };
                i64::from(
                    param_at(meta, 1) == battle.stage
                        && param_num(rank_index).is_some_and(|rank| battle.rank >= rank),
                )
            }
            ("CompleteStage", "0") => i64::from(param_at(meta, 1) == battle.stage && battle.rank >= 2),
            ("EnemyKill", "0")
                if meta.param.len() == 2
                    || param_at(meta, 1)
                        .split('^')
                        .any(|stage| stage == battle.stage) =>
            {
                battle.kills
            }
            ("StageWithEnemyKill", "2") => giant_kills(battle.enemy_stats, param_at(meta, 2)),
            ("CompleteStageCondition", condition)
                if param_at(meta, 2) == battle.stage
                    && param_num(1).is_some_and(|rank| battle.rank >= rank) =>
            {
                match condition {
                    "5" => i64::from(param_num(3).is_some_and(|max| battle.squad_size as i64 <= max)),
                    "6" | "7" => i64::from(param_num(4).is_some_and(|max| {
                        crate::act11d0::tower_captures(battle.extra_info, param_at(meta, 3))
                            .is_some_and(|towers| {
                                towers
                                    .values()
                                    .map(|capture| {
                                        if condition == "7" {
                                            capture.enemy
                                        } else {
                                            capture.ally
                                        }
                                    })
                                    .fold(0, i64::saturating_add)
                                    <= max
                            })
                    })),
                    _ => 0,
                }
            }
            _ => 0,
        }
    }

    pub(crate) fn record_wolumonde_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        battle: &WolumondeBattle<'_>,
    ) -> RuleResult {
        let id = some_or!(active_id(pkg, started_at), return Ok(()));
        if !unlocked(state) {
            return Ok(());
        }
        for meta in activity_definitions(pkg, id, false) {
            if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED {
                continue;
            }
            if inherited_diary(&meta).is_some_and(|original| {
                state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED
            }) {
                continue;
            }
            let amount = increment(&meta, battle);
            if amount <= 0 {
                continue;
            }
            let target = event_target(&meta).max(1);
            let prior = progress_value(state, &meta.id).max(
                inherited_diary(&meta)
                    .as_deref()
                    .map(|original| progress_value(state, original))
                    .unwrap_or(0),
            );
            let value = prior.saturating_add(amount).min(target);
            set_node(state, &meta, MISSION_STATE_ACTIVE, target, value)?;
        }
        Ok(())
    }
}
