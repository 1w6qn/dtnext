use dtnext_rules_core::prelude::*;

use super::{Grant, RunRewards};
use crate::rlv2::{
    add_explore_tool, add_inventory_relic, battle_reward::gain_rogue_3_totem, consumable_add,
    count_exploration_item, has_relic, portal, rogue_2_combat, rogue_3_chaos, rogue_3_modes,
    rogue_4_era, rogue_4_mechanics, rogue_5_copper, scrap, training_effects,
};

impl Grant<'_, '_> {
    pub(super) fn theme_item(&mut self, kind: &str, id: &str, count: i64) -> RuleResult {
        let RunRewards {
            pkg,
            theme,
            detail,
            now,
            ..
        } = self.run;
        match (kind, theme) {
            ("SCRAP", "rogue_6") => {
                for _ in 0..count.max(0) {
                    self.pushes
                        .extend(scrap::gain(self.state, pkg, self.current, id, now)?);
                }
            }
            ("MAX_WEIGHT", "rogue_6") => self
                .pushes
                .extend(scrap::adjust_limit(self.current, count)?),
            ("FEATURE", "rogue_5") if id == "rogue_5_relic_spband_1" && count > 0 => {
                // 天途入口会一并消耗这个特性的两个一次性效果。
                if !has_relic(self.current, id) {
                    add_inventory_relic(self.state, self.current, id, now)?;
                }
            }
            ("SPECIAL_ZONE_AP", "rogue_5") => self.sky_ap(id, count)?,
            ("SPECIAL_ZONE_AP", "rogue_6") => self.grid_steps(count),
            ("VISION", "rogue_3") => self.vision(count)?,
            ("CHAOS" | "CHAOS_PURIFY" | "CHAOS_LEVEL", "rogue_3") => self.chaos(kind, count)?,
            ("TOTEM", "rogue_3") => {
                for _ in 0..count.max(0) {
                    gain_rogue_3_totem(self.state, pkg, self.current, id, now)?;
                }
            }
            ("FRAGMENT", rogue_4_mechanics::THEME) => {
                for _ in 0..count.max(0) {
                    rogue_4_mechanics::add_fragment(self.state, pkg, self.current, id, now)?;
                }
            }
            ("MAX_WEIGHT", rogue_4_mechanics::THEME) => {
                rogue_4_mechanics::limit_bonus(self.current, count)
            }
            ("ABSTRACT_DISASTER", rogue_4_mechanics::THEME) => self
                .pushes
                .extend(rogue_4_era::clear(self.state, pkg, self.current)?),
            ("EXPLORE_TOOL", "rogue_3") if count > 0 => {
                rogue_3_modes::gain_tool(self.state, self.current, id, count, now)?;
            }
            ("EXPLORE_TOOL", "rogue_6") if count > 0 => {
                add_explore_tool(self.state, self.current, id, count, now)?;
                count_exploration_item(self.state, count);
            }
            ("COPPER", "rogue_5") if count > 0 => {
                for _ in 0..count {
                    rogue_5_copper::offer_coin(
                        self.state,
                        pkg,
                        self.current,
                        self.player,
                        id,
                        now,
                    )?;
                }
            }
            ("WRATH", "rogue_5") if count > 0 => {
                rogue_5_copper::gain_wrath(self.state, pkg, self.current, id)?
            }
            ("STASH_RECRUIT_LIMIT", "rogue_5") => {
                if count != 0 {
                    training_effects::adjust_stash(detail, &mut self.current["inventory"], count)?;
                }
            }
            (
                "KEY_POINT" | "ACTIVE_TOOL" | "FRAGMENT" | "TOTEM_EFFECT" | "SCRAP" | "COPPER"
                | "COPPER_BUFF" | "COPPER_DRAW_NUM" | "DIVINATION_KIT" | "EXPLORE_TOOL"
                | "MAX_WEIGHT",
                _,
            ) => consumable_add(self.current, id, count),
            ("SAN_POINT", "rogue_2") => rogue_2_combat::add_light(self.current, count),
            ("PILL" | "BIGPILL", "rogue_2") if count > 0 => {
                rogue_2_combat::evolve(self.state, self.current, kind == "BIGPILL")?
            }
            _ => consumable_add(self.current, id, count),
        }
        Ok(())
    }

    fn sky_ap(&mut self, id: &str, count: i64) -> RuleResult {
        if !portal::change_sky_ap(self.current, self.player, count)? {
            consumable_add(self.current, id, count);
        }
        Ok(())
    }

    fn grid_steps(&mut self, count: i64) {
        let remaining = self.current["module"]["gridZone"]["stepRemain"].i64_or_zero();
        self.current["module"]["gridZone"]["stepRemain"] =
            json!(remaining.saturating_add(count).max(0));
    }

    fn vision(&mut self, count: i64) -> RuleResult {
        let pkg = self.run.pkg;
        crate::rlv2::runtime::with_player(self.current, self.player, |current| {
            rogue_3_chaos::grant_vision(self.state, current, pkg, count);
            rogue_3_modes::record_vision(self.state, current)
        })
    }

    fn chaos(&mut self, kind: &str, count: i64) -> RuleResult {
        let RunRewards { pkg, now, .. } = self.run;
        let before = self.current["module"]["chaos"]["value"].i64_or_zero();
        match kind {
            "CHAOS" => rogue_3_chaos::change(self.state, self.current, pkg, count),
            "CHAOS_PURIFY" => rogue_3_chaos::change(self.state, self.current, pkg, count.saturating_neg()),
            _ => rogue_3_chaos::change_level(self.state, self.current, pkg, count),
        }?;
        rogue_3_chaos::growth_reward(self.state, pkg, self.current, self.player, before);
        rogue_3_chaos::record_changes(self.state, pkg, self.current, now)
    }

    pub(super) fn dice_points(&mut self, count: i64) {
        if let Some(dice) = self
            .current
            .get_mut("module")
            .and_then(|m| m.get_mut("dice"))
            .and_then(Value::as_object_mut)
        {
            let cur = dice.field_i64("count").unwrap_or(0);
            dice.insert("count".into(), json!((cur + count).max(0)));
        }
    }
}
