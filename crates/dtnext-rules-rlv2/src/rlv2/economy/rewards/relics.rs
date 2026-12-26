mod effects;

use dtnext_rules_core::prelude::*;

use super::{Grant, RunRewards};
use crate::rlv2::{
    content, gain_exploration_relic, next_slot_index, rogue_4_mechanics, rogue_4_relics,
    rogue_6_relics, run_counter_add, training_effects, RelicBuff,
};

pub(super) fn resolve<'a>(
    run: RunRewards<'a>,
    current: &Value,
    id: &'a str,
    count: i64,
) -> Option<&'a str> {
    if !matches!(run.theme, "rogue_3" | "rogue_4" | "rogue_5") {
        return Some(id);
    }
    match content::resolve_relic_family(run.pkg, current, id) {
        Some(_) if count <= 0 || content::has_relic_family(run.pkg, current, id) => None,
        Some(effective) => Some(effective),
        None => Some(id),
    }
}

impl Grant<'_, '_> {
    pub(super) fn gain_relic(&mut self, id: &str, count: i64) -> RuleResult {
        let RunRewards {
            pkg,
            theme,
            detail,
            now,
            ..
        } = self.run;
        if theme == "rogue_3" && count > 0 && self.player["state"].as_str() != Some("INIT") {
            run_counter_add(self.state, &["samiRelics"], count);
        }
        if theme == "rogue_6" {
            if count > 0 {
                self.pushes.extend(rogue_6_relics::gain(
                    self.state,
                    pkg,
                    detail,
                    self.current,
                    self.player,
                    id,
                    now,
                )?);
            }
        } else {
            self.store_relic(id, count)?;
            if count > 0 {
                match theme {
                    rogue_4_mechanics::THEME => self.pushes.extend(rogue_4_relics::on_gain(
                        self.state,
                        pkg,
                        detail,
                        self.current,
                        self.player,
                        id,
                        now,
                    )?),
                    "rogue_5" => self.rogue_5_effects(id)?,
                    "rogue_1" => self.rogue_1_effects(id)?,
                    "rogue_2" => self.rogue_2_effects(id)?,
                    "rogue_3" => self.rogue_3_effects(id)?,
                    _ => {}
                }
            }
        }
        if count > 0 && theme != rogue_4_mechanics::THEME {
            let mut troop = self
                .current
                .get("troop")
                .cloned()
                .unwrap_or_else(|| json!({ "chars": {} }));
            for _ in 0..count.min(10) {
                training_effects::apply_band(self.state, pkg, theme, id, &mut troop)?;
            }
            self.current["troop"] = troop;
        }
        Ok(())
    }

    fn store_relic(&mut self, id: &str, count: i64) -> RuleResult {
        let RunRewards {
            pkg, theme, now, ..
        } = self.run;
        let layer_slot = if theme == "rogue_5" && count > 0 {
            self.initial_layer(id).map(|layer| {
                let slots = self.current["inventory"]["relic"]
                    .object_entries()
                    .map(|(id, _)| id);
                (next_slot_index(slots, "r_", 0), layer)
            })
        } else {
            None
        };
        gain_exploration_relic(self.state, pkg, self.current, theme, id, now)?;
        if let Some((slot, layer)) = layer_slot {
            if let Some(item) = self.current["inventory"]["relic"]
                .get_mut(slot)
                .filter(|item| item["id"].as_str() == Some(id) && item.get("layer").is_none())
            {
                item["layer"] = json!(layer);
            }
        }
        Ok(())
    }

    fn initial_layer(&self, id: &str) -> Option<i64> {
        self.relic_buffs(id).find_map(|effect| {
            if !matches!(
                effect.key.as_str(),
                "layer_after_battle_data" | "layer_select_choice"
            ) || effect.text("src").as_deref() != Some(id)
            {
                return None;
            }
            let init = effect.num("init")?;
            (init.is_finite() && init > 0.0 && init.fract() == 0.0).then_some(init as i64)
        })
    }

    fn relic_buffs(&self, id: &str) -> impl Iterator<Item = RelicBuff> {
        let RunRewards { pkg, theme, .. } = self.run;
        content::run_relic_buffs(pkg, self.current, theme, id)
            .into_iter()
            .flatten()
    }
}
