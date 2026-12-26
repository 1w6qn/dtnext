mod inventory;
mod modules;
mod properties;
mod relics;

use dtnext_rules_core::prelude::*;

use super::{credit_gold, record_capacity, wallet, GrantOrigin, RunRewards};
use crate::rlv2::{
    add_property_i64, rogue_1_opening, rogue_2_modes, rogue_2_progress, roguelike_item_type,
    sample_cap,
};

struct Grant<'a, 's> {
    run: RunRewards<'a>,
    state: &'s mut PlayerState,
    player: &'s mut Value,
    current: &'s mut Value,
    rogue_1_exploring: bool,
    pushes: Vec<Value>,
}

pub(super) fn grant(
    mut run: RunRewards<'_>,
    state: &mut PlayerState,
    player: &mut Value,
    current: &mut Value,
    id: &str,
    count: i64,
    actual: Option<&str>,
) -> RuleResult<Vec<Value>> {
    let RunRewards {
        pkg,
        theme,
        detail,
        origin,
        ..
    } = run;
    let count = match origin {
        GrantOrigin::LevelUp => count,
        GrantOrigin::PostedBattle if theme == "rogue_1" => count,
        _ => wallet(theme)
            .adjust_award
            .map_or(count, |adjust| adjust(pkg, current, id, count)),
    };
    // 战后已展示的数量只结算一次，物品触发的追加奖励仍按发放时的效果计价。
    if matches!(origin, GrantOrigin::PostedBattle) {
        run.origin = GrantOrigin::Standard;
    }
    let kind = roguelike_item_type(detail, id).unwrap_or("NONE");
    if player["state"].as_str() != Some("INIT") {
        rogue_2_modes::progress(pkg, current, player, "ITEM_GET", kind, count);
        rogue_2_modes::progress(
            pkg,
            current,
            player,
            "ITEM_COST",
            kind,
            count.saturating_neg(),
        );
    }
    let rogue_1_exploring = theme == "rogue_1" && player["state"] != "INIT";
    Grant {
        run,
        state,
        player,
        current,
        rogue_1_exploring,
        pushes: Vec::new(),
    }
    .settle(kind, id, count, actual)
}

impl Grant<'_, '_> {
    fn secondary(&mut self, id: &str, count: i64) -> RuleResult {
        self.pushes.extend(
            self.run
                .give(self.state, self.player, self.current, id, count)?,
        );
        Ok(())
    }

    fn settle(
        mut self,
        kind: &str,
        id: &str,
        count: i64,
        actual: Option<&str>,
    ) -> RuleResult<Vec<Value>> {
        let RunRewards { pkg, theme, .. } = self.run;
        match kind {
            "GOLD" => credit_gold(self.state, self.player, theme, count, false),
            "HP" => self.change_hp(count),
            "HPMAX" => self.change_max_hp(count),
            "POPULATION" => self.change_hope(count),
            "EXP" => self.gain_experience(count)?,
            "SQUAD_CAPACITY" => {
                add_property_i64(self.player, "capacity", count);
                record_capacity(self.state, theme, self.player)?;
            }
            "SHIELD" => add_property_i64(self.player, "shield", count),
            "RELIC" | "LEGACY" => {
                let Some(relic) =
                    relics::resolve(self.run, self.current, actual.unwrap_or(id), count)
                else {
                    return Ok(self.pushes);
                };
                self.gain_relic(relic, count)?;
            }
            "LOCKED_TREASURE" => self.open_chest(actual)?,
            "CUSTOM_TICKET" => self.custom_ticket(id, count)?,
            "RECRUIT_TICKET" | "UPGRADE_TICKET" => self.recruit_tickets(id, count)?,
            "ACTIVE_TOOL" if count > 0 => self.active_tool(id, count)?,
            "DICE_POINT" => self.dice_points(count),
            "CAPSULE" => self.capsule(id, count, actual)?,
            "BP_POINT" => self.battle_pass_points(count)?,
            "NONE" | "BAND" | "GROW_POINT" | "RL_BP" | "RL_GP" => {}
            _ => self.theme_item(kind, id, count)?,
        }
        if self.rogue_1_exploring {
            rogue_1_opening::refresh_mission(self.state, pkg, self.player);
        }
        if theme == "rogue_2" && matches!(kind, "RELIC" | "CAPSULE") {
            rogue_2_progress::note_symbols(self.state, self.current)?;
        }
        Ok(self.pushes)
    }

    fn battle_pass_points(&mut self, count: i64) -> RuleResult {
        let RunRewards {
            pkg, theme, now, ..
        } = self.run;
        let path = ["rlv2", "outer", theme, "bp", "point"];
        let cur = self.state.get_i64_or_zero(&path);
        let cap = sample_cap(pkg, theme, now).or_internal("里程碑上限配置无效")?;
        self.state
            .set_i64(&path, cur.saturating_add(count).min(cap).max(cur))?;
        Ok(())
    }
}
