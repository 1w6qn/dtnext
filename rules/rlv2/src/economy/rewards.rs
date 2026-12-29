mod inventory;
mod modules;
mod pools;
mod properties;
mod relics;

use dtnext_rules_core::prelude::*;

use super::{credit_gold, record_capacity, wallet, GrantOrigin, RunRewards};
use crate::{
    add_property_i64, apply_resource_gain,
    buffs::{configured_item, RewardTarget},
    random, rogue_1_opening, rogue_2_modes, roguelike_item_type, runtime,
    sample_cap, RelicBuff, SeededRng,
};
pub(crate) use pools::draw_small_gift;
pub(crate) use relics::newest_relic_slot;

struct Grant<'a, 's> {
    run: RunRewards<'a>,
    state: &'s mut PlayerState,
    player: &'s mut Value,
    current: &'s mut Value,
    rogue_1_exploring: bool,
    active_relics: Vec<String>,
    pushes: Vec<Value>,
}

pub(super) fn grant(
    run: RunRewards<'_>,
    state: &mut PlayerState,
    player: &mut Value,
    current: &mut Value,
    id: &str,
    count: i64,
    actual: Option<&str>,
) -> RuleResult<Vec<Value>> {
    let mut grant = Grant::new(run, state, player, current);
    match RewardTarget::parse(id) {
        RewardTarget::Item(id) => grant.settle(id, count, actual, run.origin)?,
        RewardTarget::Pool(pool) => {
            let mut rng = SeededRng::new(random::draw(
                grant.state,
                grant.current,
                "rewardPool",
                pool,
            )?);
            grant.award_pool(pool, count, &mut rng)?;
        }
    }
    Ok(grant.pushes)
}

impl RunRewards<'_> {
    pub(crate) fn virtues(
        self,
        state: &mut PlayerState,
        player: &mut Value,
        current: &mut Value,
        virtues: Vec<String>,
    ) -> RuleResult<Vec<Value>> {
        let mut grant = Grant::new(self, state, player, current);
        grant.activate_virtues(virtues)?;
        Ok(grant.pushes)
    }

    pub(crate) fn activate_held(
        self,
        state: &mut PlayerState,
        player: &mut Value,
        current: &mut Value,
        id: &str,
    ) -> RuleResult<Vec<Value>> {
        let mut grant = Grant::new(self, state, player, current);
        grant.activate_relic(id)?;
        Ok(grant.pushes)
    }

    pub(crate) fn triggered_rewards(
        self,
        state: &mut PlayerState,
        player: &mut Value,
        current: &mut Value,
        buffs: impl Iterator<Item = RelicBuff>,
        rng: &mut SeededRng,
    ) -> RuleResult<Vec<Value>> {
        let mut grant = Grant::new(self, state, player, current);
        for buff in buffs {
            let (id, count) = configured_item(&buff)?;
            grant.reward(RewardTarget::parse(id), count, rng)?;
        }
        Ok(grant.pushes)
    }
}

impl<'a, 's> Grant<'a, 's> {
    fn new(
        run: RunRewards<'a>,
        state: &'s mut PlayerState,
        player: &'s mut Value,
        current: &'s mut Value,
    ) -> Self {
        let rogue_1_exploring = run.theme == "rogue_1" && player["state"] != "INIT";
        Self {
            run,
            state,
            player,
            current,
            rogue_1_exploring,
            active_relics: Vec::new(),
            pushes: Vec::new(),
        }
    }

    fn reward(&mut self, target: RewardTarget<'_>, count: i64, rng: &mut SeededRng) -> RuleResult {
        match target {
            RewardTarget::Item(id) => self.secondary(id, count),
            RewardTarget::Pool(pool) => self.award_pool(pool, count, rng),
        }
    }

    fn secondary(&mut self, id: &str, count: i64) -> RuleResult {
        self.settle(id, count, None, GrantOrigin::Effect)
    }

    fn adjust(&mut self, id: &str, count: i64, origin: GrantOrigin) -> i64 {
        let RunRewards { pkg, theme, .. } = self.run;
        // 战后已展示的数量只结算一次，嵌套发放从新的基础数量计算。
        match origin {
            GrantOrigin::LevelUp => count,
            GrantOrigin::PostedBattle if theme == "rogue_1" => count,
            _ => match wallet(theme).adjust_award {
                Some(adjust) => runtime::with_player(self.current, self.player, |current| {
                    adjust(pkg, current, id, count)
                }),
                None => count,
            },
        }
    }

    fn settle(
        &mut self,
        id: &str,
        count: i64,
        actual: Option<&str>,
        origin: GrantOrigin,
    ) -> RuleResult {
        if count == 0 {
            return Ok(());
        }
        let RunRewards {
            pkg, theme, detail, ..
        } = self.run;
        let kind = roguelike_item_type(detail, id)
            .ok_or_else(|| RuleError::internal(format!("{theme} 奖励物品 {id} 不在原包中")))?;
        let count = self.adjust(id, count, origin);
        let before = self.balance(kind, id);
        match kind {
            "GOLD" => credit_gold(self.state, self.player, theme, count, false),
            "HP" if count > 0 && theme == "rogue_1" && matches!(origin, GrantOrigin::Effect) => {
                apply_resource_gain(&mut self.player["property"], detail, id, count)
            }
            "HP" => self.change_hp(count),
            "HPMAX" => self.change_max_hp(count),
            "POPULATION" => self.change_hope(count),
            "EXP" => self.gain_experience(count)?,
            "SQUAD_CAPACITY" => {
                add_property_i64(self.player, "capacity", count);
                record_capacity(self.state, theme, &self.player["property"])?;
            }
            "SHIELD" => add_property_i64(self.player, "shield", count),
            "RELIC" | "LEGACY" => {
                if count < 0 || !self.gain_relic(actual.unwrap_or(id))? {
                    return Ok(());
                }
            }
            "LOCKED_TREASURE" => self.open_chest(actual)?,
            "CUSTOM_TICKET" => self.custom_ticket(id, count, origin)?,
            "RECRUIT_TICKET" | "UPGRADE_TICKET" => self.recruit_tickets(id, count, origin)?,
            "ACTIVE_TOOL" if count > 0 => self.active_tool(id)?,
            "DICE_POINT" => self.dice_points(count),
            "CAPSULE" => self.capsule(id, count, actual)?,
            "BP_POINT" => self.battle_pass_points(count)?,
            "NONE" | "BAND" | "GROW_POINT" | "RL_BP" | "RL_GP" => return Ok(()),
            _ => self.theme_item(kind, id, count)?,
        }
        if theme == "rogue_2" && self.player["state"] != "INIT" {
            let changed = before
                .zip(self.balance(kind, id))
                .map_or(count, |(old, new)| new.saturating_sub(old));
            let event = if changed > 0 { "ITEM_GET" } else { "ITEM_COST" };
            rogue_2_modes::progress(
                pkg,
                self.current,
                self.player,
                event,
                kind,
                changed.saturating_abs(),
            );
        }
        if self.rogue_1_exploring {
            rogue_1_opening::refresh_mission(self.state, pkg, self.player);
        }
        if matches!(theme, "rogue_2" | "rogue_6") && matches!(kind, "RELIC" | "CAPSULE") {
            crate::archive::collections::note_symbols(self.state, self.current)?;
        }
        Ok(())
    }

    fn balance(&self, kind: &str, id: &str) -> Option<i64> {
        let property = &self.player["property"];
        let module = &self.current["module"];
        Some(match kind {
            "GOLD" => property["gold"].i64_or_zero(),
            "HP" => property["hp"]["current"].i64_or_zero(),
            "HPMAX" => property["hp"]["max"].i64_or_zero(),
            "POPULATION" => super::available_hope(self.player),
            "SQUAD_CAPACITY" => property["capacity"].i64_or_zero(),
            "SHIELD" => property["shield"].i64_or_zero(),
            "KEY_POINT" => self.current["inventory"]["consumable"][id].i64_or_zero(),
            "DICE_POINT" => module["dice"]["count"].i64_or_zero(),
            "SAN_POINT" => module["san"]["sanity"].i64_or_zero(),
            _ => return None,
        })
    }

    fn battle_pass_points(&mut self, count: i64) -> RuleResult {
        let RunRewards {
            pkg, theme, now, ..
        } = self.run;
        let path = ["rlv2", "outer", theme, "bp", "point"];
        let cur = self.state.get_i64_or_zero(&path);
        let cap = sample_cap(pkg, theme, now).or_internal("里程碑上限配置无效")?;
        let next = cur.saturating_add(count).min(cap).max(cur);
        let credited = next - cur;
        crate::seed_mode::record_sample_credit(
            self.state, theme, &self.current["game"], credited, count.saturating_sub(credited),
        )?;
        self.state.set_i64(&path, next)?;
        Ok(())
    }
}
