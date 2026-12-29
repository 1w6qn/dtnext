use dtnext_rules_core::prelude::*;

use super::{record_capacity, Grant, RunRewards};
use crate::rlv2::{
    add_hp, add_property_i64, battle, clamp_hp_current, collection, common, inventory, rogue_2_modes,
    rogue_5_combat, rogue_6_relics,
};

impl Grant<'_, '_> {
    pub(super) fn change_hp(&mut self, count: i64) {
        let RunRewards { pkg, theme, .. } = self.run;
        if count < 0 {
            let paid = inventory::spend_hp_keep_one(self.state, theme, self.player, count.saturating_neg());
            if theme == "rogue_5" {
                rogue_5_combat::record_hp_cost(pkg, self.current, paid);
            }
            return;
        }
        add_hp(self.player, "current", count);
        if theme != "rogue_1" || self.player["property"]["hp"]["max"].i64_or_zero() > 0 {
            clamp_hp_current(self.player);
        }
    }

    pub(super) fn change_max_hp(&mut self, count: i64) {
        if self.run.theme == "rogue_2" && count < 0 {
            let maximum = self.player["property"]["hp"]["max"].as_i64().unwrap_or(1);
            self.player["property"]["hp"]["max"] = json!(maximum.saturating_add(count).max(1));
            clamp_hp_current(self.player);
        } else {
            add_hp(self.player, "current", count);
            add_hp(self.player, "max", count);
            if self.run.theme == "rogue_3" && count < 0 {
                for key in ["current", "max"] {
                    let hp = &mut self.player["property"]["hp"][key];
                    *hp = json!(hp.i64_or_zero().max(1));
                }
            }
        }
    }

    fn counts_hope(&self) -> bool {
        matches!(self.run.theme, "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6")
            || self.rogue_1_exploring
    }

    pub(super) fn change_hope(&mut self, count: i64) {
        let track = self.counts_hope();
        let key = if count >= 0 { "max" } else { "cost" };
        let delta = if count >= 0 { count } else { -count };
        if let Some(property) = self.player.get_mut("property").filter(|v| v.is_object()) {
            let population = &mut property["population"];
            if !population.is_object() {
                *population = json!({});
            }
            let before = population["max"].i64_or_zero();
            common::increment(&mut population[key], delta);
            if track {
                collection::gain_hope(self.state, population["max"].i64_or_zero().saturating_sub(before));
            }
        }
    }

    pub(super) fn gain_experience(&mut self, count: i64) -> RuleResult {
        let RunRewards {
            pkg,
            theme,
            detail,
            now,
            ..
        } = self.run;
        let before = self.player["property"]["level"].as_i64().unwrap_or(1);
        let rows = battle::player_level_table(detail)?;
        add_property_i64(self.player, "exp", count);
        if !self.player["property"].is_object() {
            return Ok(());
        }
        let mut property = self.player["property"].clone();
        let hope = property["population"]["max"].i64_or_zero();
        let limit = property["maxLevel"].as_i64().unwrap_or(i64::MAX);
        let exp = property["exp"].i64_or_zero();
        let (level, exp) = battle::advance_levels(&rows, before, limit, exp, |row| {
            if row.population_up != 0 {
                rogue_2_modes::progress(
                    pkg,
                    self.current,
                    self.player,
                    "ITEM_GET",
                    "POPULATION",
                    row.population_up,
                );
            }
            row.apply_stats(&mut property, i64::saturating_add);
        });
        let gained = if self.counts_hope() {
            property["population"]["max"].i64_or_zero().saturating_sub(hope)
        } else { 0 };
        collection::gain_experience(self.state, count, level - before, gained);
        property["level"] = json!(level);
        property["exp"] = json!(exp);
        self.player["property"] = property;
        if theme == "rogue_5" {
            rogue_5_combat::level_rewards(self.state, pkg, self.current, self.player, before, now)?;
        }
        if theme == "rogue_6" {
            rogue_6_relics::triggers::level_rewards(pkg, self.current, self.player, before);
        }
        record_capacity(self.state, theme, &self.player["property"])
    }
}
