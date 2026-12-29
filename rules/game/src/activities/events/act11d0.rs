pub mod fog;
pub(crate) mod mission_rules;

use crate::battle::activity::{DropRound, Drops};
use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::window;

pub(crate) const ORIGINAL: &str = "act11d0";
pub(crate) const RERUN: &str = "act5sre";
const RETRO: &str = "permanent_sidestory_4_Twilight_Of_Wolumonde";
const TYPE: &str = "TYPE_ACT9D0";
const COIN: &str = "act11d0_token_currency";
const RERUN_COIN: &str = "act11d0_token_currency_rep_1";

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    window::edition_at(package, now, reward_period, [RERUN, ORIGINAL])
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    edition_at(package, now, false)
}

pub fn missions_available(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some()
}

crate::activities::shared::side_story::story_stages! {
    "act11d0_", RETRO;
    active: active_id,
    allowed: |state, stage, archived| archived || fog::stage_unlocked(state, stage),
}

/// 活动开启、复刻继承进度或区域分期开放时，已满足前置的入口可能没有新的通关事件。
pub(crate) fn seed_stage_entries(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if active_id(package, now).is_none() {
        return Ok(());
    }
    STAGES.seed_entries(state, package, now, ["act11d0_st01", "act11d0_ex01", "act11d0_mo01"])
}

crate::activities::shared::currency::edition_shops! {
    grant_currency;
    [(ORIGINAL, "shop_act11d0", COIN), (RERUN, "shop_act5sre", RERUN_COIN)]
    => |state, id, shop, _item, gain| ShopCoin::new(shop, ["activity", TYPE, id, "coin"]).credit_mirrors(state, gain)
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    if let Some((edition, coin)) = drops.edition_currency(
        &round.stage.stage_id, "act11d0_", CURRENCIES, || active_id(round.package, round.started_at),
    ) {
        drops.append_coin_drops(round, edition, coin, "ACTIVITY_COIN");
    }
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
        let count = dtnext_rules_core::battle_stats::nonnegative_stat(value)?;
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
