mod effects;

use dtnext_rules_core::prelude::*;

use super::{Grant, RunRewards};
use crate::rlv2::{
    content, gain_exploration_relic, rogue_2_story, rogue_4_relics, rogue_5_mechanics,
    rogue_6_relics, run_counter_add, training_effects, RelicBuff,
};

pub(in crate::rlv2) fn newest_relic_slot(current: &Value, id: &str) -> Option<String> {
    current["inventory"]["relic"]
        .object_entries()
        .filter(|(_, relic)| relic["id"].as_str() == Some(id) && relic["used"] != true)
        .max_by_key(|(slot, _)| {
            slot.strip_prefix("r_")
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0)
        })
        .map(|(slot, _)| slot.clone())
}

impl Grant<'_, '_> {
    pub(super) fn gain_relic(&mut self, id: &str) -> RuleResult<bool> {
        let RunRewards {
            pkg, theme, now, ..
        } = self.run;
        let variant;
        let id = if theme == "rogue_6" {
            let Some(stored) = rogue_6_relics::store(self.state, pkg, self.current, id, now)?
            else {
                return Ok(false);
            };
            variant = stored;
            variant.as_str()
        } else {
            let mut effective = id;
            if matches!(theme, "rogue_3" | "rogue_4" | "rogue_5") {
                if let Some(resolved) = content::resolve_relic_family(pkg, self.current, id) {
                    if content::has_relic_family(pkg, self.current, id) {
                        return Ok(false);
                    }
                    effective = resolved;
                }
            }
            gain_exploration_relic(self.state, pkg, self.current, theme, effective, now)?;
            effective
        };
        self.activate_relic(id)?;
        if theme != "rogue_4" {
            let mut troop = self.current["troop"].take();
            if troop.is_null() {
                troop = json!({ "chars": {} });
            }
            training_effects::apply_band(self.state, pkg, theme, id, &mut troop)?;
            self.current["troop"] = troop;
        }
        Ok(true)
    }

    pub(super) fn activate_relic(&mut self, id: &str) -> RuleResult {
        let RunRewards {
            pkg,
            theme,
            detail,
            now,
            ..
        } = self.run;
        let base = content::base_relic_id(pkg, theme, id);
        if self.active_relics.iter().any(|source| source == base) {
            return Err(RuleError::internal(format!(
                "收藏品即时奖励循环触发 {base}"
            )));
        }
        let slot = newest_relic_slot(self.current, id)
            .ok_or_else(|| RuleError::internal(format!("收藏品 {id} 缺少激活槽位")))?;
        let buffs = content::relic_buffs(pkg, theme, id)
            .ok_or_else(|| RuleError::internal(format!("收藏品 {id} 缺少原包效果")))?;

        // 限制作用于当前调用链，同一来源的后续行与其他槽位可继续触发。
        self.active_relics.push(base.to_owned());
        match theme {
            "rogue_1" if self.rogue_1_exploring => {
                run_counter_add(self.state, &["gainedRelics"], 1)
            }
            "rogue_3" if self.player["state"] != "INIT" => {
                run_counter_add(self.state, &["samiRelics"], 1)
            }
            "rogue_4" => {
                rogue_4_relics::prepare_gain(self.state, pkg, self.current, id, &slot, &buffs)?
            }
            "rogue_5" => self.prepare_rogue_5(id, &slot, &buffs)?,
            _ => {}
        }
        self.execute_effects(id, &slot, &buffs)?;
        match theme {
            "rogue_2" => self.pushes.extend(rogue_2_story::relic_ending_preview(
                detail,
                self.current,
                self.player,
                id,
            )),
            "rogue_4" => {
                rogue_4_relics::refresh_gain(self.state, pkg, detail, self.current, self.player)?
            }
            "rogue_5" => {
                rogue_5_mechanics::on_story_relic(self.current, self.player, id);
                self.multiply_items(id, now)?;
            }
            "rogue_6" => rogue_6_relics::triggers::dynamic_layers(self.state, pkg, self.current),
            _ => {}
        }
        self.active_relics.pop();
        Ok(())
    }

    fn prepare_rogue_5(&mut self, id: &str, slot: &str, buffs: &[RelicBuff]) -> RuleResult {
        let RunRewards { pkg, now, .. } = self.run;
        let initial = buffs.iter().find_map(|buff| {
            if !matches!(
                buff.key.as_str(),
                "layer_after_battle_data" | "layer_select_choice"
            ) || buff.label_value("src") != Some(id)
            {
                return None;
            }
            let init = buff.num("init")?;
            (init > 0.0 && init.fract() == 0.0).then_some(init as i64)
        });
        if let Some(layer) = initial {
            let relic = &mut self.current["inventory"]["relic"][slot];
            if relic.get("layer").is_none() {
                relic["layer"] = json!(layer);
            }
        }
        if id == rogue_5_mechanics::SHUTTLE {
            crate::rlv2::portal::reveal_current_shops(
                self.state,
                pkg,
                self.current,
                self.player,
                now,
            )?;
        }
        Ok(())
    }
}
