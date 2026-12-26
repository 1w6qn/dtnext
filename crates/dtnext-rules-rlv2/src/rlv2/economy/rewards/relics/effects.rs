use dtnext_rules_core::prelude::*;

use super::{Grant, RunRewards};
use crate::rlv2::{
    add_hp, add_property_i64, apply_resource_gain, dice, economy::NativeResource, portal, push,
    rogue_2_combat, rogue_2_story, rogue_5_copper, rogue_5_mechanics, roguelike_item_type,
    run_counter_add, RelicBuff,
};

impl Grant<'_, '_> {
    pub(super) fn rogue_5_effects(&mut self, id: &str) -> RuleResult {
        let RunRewards {
            pkg, detail, now, ..
        } = self.run;
        if self.relic_buffs(id).any(|buff| buff.key == "wrath_pacify") {
            rogue_5_copper::pacify(self.state, pkg, self.current)?;
        }
        if id == rogue_5_mechanics::SHUTTLE {
            portal::reveal_current_shops(self.state, pkg, self.current, self.player, now)?;
        }
        for buff in self.relic_buffs(id) {
            if convert_current_life(detail, self.player, &buff)
                || buff.key != "immediate_reward"
                || buff.text("zone_type").is_some()
            {
                continue;
            }
            let (Some(resource), Some(amount)) = (buff.text("id"), buff.num("count")) else {
                continue;
            };
            if resource != id && amount > 0.0 {
                self.secondary(&resource, amount as i64)?;
            }
        }
        rogue_5_mechanics::on_story_relic(self.current, self.player, id);
        for (resource, extra, multiplier) in rogue_5_mechanics::random_item_multipliers(
            pkg,
            detail,
            self.current,
            self.player,
            id,
            now,
        ) {
            self.secondary(&resource, extra)?;
            self.pushes.push(push::message(
                "rlv2ItemRandMultiply",
                json!({"id":resource,"mult":multiplier}),
            ));
        }
        Ok(())
    }

    pub(super) fn rogue_1_effects(&mut self, id: &str) -> RuleResult {
        let detail = self.run.detail;
        if self.rogue_1_exploring {
            run_counter_add(self.state, &["gainedRelics"], 1);
        }
        for buff in self.relic_buffs(id) {
            if buff.key != "immediate_reward" {
                continue;
            }
            let (Some(resource), Some(amount)) = (buff.text("id"), buff.num("count")) else {
                continue;
            };
            match roguelike_item_type(detail, &resource) {
                Some("HP") => apply_resource_gain(
                    &mut self.player["property"],
                    detail,
                    &resource,
                    amount as i64,
                ),
                Some("GOLD" | "POPULATION" | "SQUAD_CAPACITY" | "EXP" | "UPGRADE_TICKET") => {
                    self.secondary(&resource, amount as i64)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn rogue_2_effects(&mut self, id: &str) -> RuleResult {
        let RunRewards {
            pkg, detail, now, ..
        } = self.run;
        for buff in self.relic_buffs(id) {
            let amount = buff.num("count").unwrap_or(0.0) as i64;
            match buff.key.as_str() {
                "immediate_reward" | "immediate_cost" => {
                    let reward = some_or!(buff.text("id").filter(|reward| reward != id), continue);
                    let count = if buff.key == "immediate_cost" {
                        -amount
                    } else {
                        amount
                    };
                    if count != 0 {
                        self.secondary(&reward, count)?;
                    }
                }
                "immediate_mutation" => {
                    dice::grant_immediate_mutation(self.state, pkg, detail, self.current, now, id)?
                }
                "immediate_virtue" => dice::grant_immediate_virtues(
                    detail,
                    self.current,
                    now,
                    id,
                    amount.max(0) as usize,
                ),
                "upgrade_dice" => rogue_2_combat::upgrade_dice(pkg, self.current),
                "count_a_to_b" => {
                    convert_current_life(detail, self.player, &buff);
                }
                _ => {}
            }
        }
        self.pushes.extend(rogue_2_story::relic_ending_preview(
            detail,
            self.current,
            self.player,
            id,
        ));
        Ok(())
    }

    pub(super) fn rogue_3_effects(&mut self, id: &str) -> RuleResult {
        let detail = self.run.detail;
        for buff in self.relic_buffs(id) {
            if convert_current_life(detail, self.player, &buff) {
                continue;
            }
            let sign = match buff.key.as_str() {
                "immediate_reward" => 1,
                "immediate_cost" => -1,
                _ => continue,
            };
            let Some(resource) = buff.text("id") else {
                continue;
            };
            let Some(amount) = buff.num("count") else {
                continue;
            };
            let Some(kind) = roguelike_item_type(detail, &resource) else {
                continue;
            };
            if matches!(
                kind,
                "HPMAX"
                    | "HP"
                    | "GOLD"
                    | "VISION"
                    | "CHAOS"
                    | "CHAOS_PURIFY"
                    | "CHAOS_LEVEL"
                    | "SHIELD"
                    | "POPULATION"
                    | "SQUAD_CAPACITY"
                    | "UPGRADE_TICKET"
            ) {
                self.secondary(&resource, sign * amount as i64)?;
                if kind == "HPMAX" && sign * (amount as i64) < 0 {
                    for key in ["current", "max"] {
                        let hp = &mut self.player["property"]["hp"][key];
                        *hp = json!(hp.as_i64().unwrap_or(1).max(1));
                    }
                }
            }
        }
        Ok(())
    }
}

fn convert_current_life(detail: &Record<'_>, player: &mut Value, buff: &RelicBuff) -> bool {
    if buff.key != "count_a_to_b"
        || !NativeResource::Hp
            .id(detail)
            .is_some_and(|id| buff.label_value("id_a") == Some(id))
        || !NativeResource::Shield
            .id(detail)
            .is_some_and(|id| buff.label_value("id_b") == Some(id))
    {
        return false;
    }
    let converted = player["property"]["hp"]["current"]
        .i64_or_zero()
        .saturating_sub(1)
        .max(0);
    add_hp(player, "current", -converted);
    add_property_i64(player, "shield", converted);
    true
}
