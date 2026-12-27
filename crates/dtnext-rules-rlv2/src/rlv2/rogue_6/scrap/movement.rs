mod passives;

use dtnext_rules_core::prelude::*;

use super::{
    add_value, broke, effective_buffs, gain, has_relic_buff, inventory, inventory_mut, kind,
    module_definition, move_definition, positive_valuation, remove, scrap_mut, vehicle_change,
};
use crate::rlv2::{
    add_property_i64, event_kind, rng_below, rogue_6::reward_pools, run_counter_add, shop,
    SeededRng,
};

const BATTLE_MASK: i64 = event_kind::BATTLE_NORMAL
    | event_kind::BATTLE_ELITE
    | event_kind::BATTLE_BOSS
    | event_kind::RESIDENT;

struct Movement<'a> {
    state: &'a mut PlayerState,
    pkg: &'a crate::Context<'a>,
    data: Record<'a>,
    current: &'a mut Value,
    player: &'a mut Value,
    now: i64,
    node_kind: i64,
    pushes: Vec<Value>,
}

pub(in crate::rlv2) fn movement_effects(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
    node_kind: i64,
    distance: i64,
    reveals: i64,
    vehicle: Option<&str>,
) -> RuleResult<Vec<Value>> {
    let mut movement = Movement {
        state,
        pkg,
        data: module_definition(pkg).or_internal("零件定义缺失")?,
        current,
        player,
        now,
        node_kind,
        pushes: Vec::new(),
    };
    movement.revalue_goods(distance, reveals)?;
    if shop::is_rogue_6_merchant(node_kind) {
        movement.grant_shop_rewards()?;
    }
    if let Some(inst) = vehicle {
        movement.use_vehicle(inst)?;
        movement.trigger_passives(inst)?;
    }
    Ok(movement.pushes)
}

fn valuation_trade(data: &Record<'_>) -> Option<(i64, i64)> {
    let desc = data
        .dict_record("GoodsScrapData", "rogue_6_scrap_G_14")?
        .str("ScrapDesc")?
        .strip_prefix("初始估价较低，每次移动后，消耗")?;
    let (cost, gain) = desc.strip_suffix("估价")?.split_once("源石锭，获得")?;
    Some((positive_valuation(cost)?, positive_valuation(gain)?))
}

impl Movement<'_> {
    fn revalue_goods(&mut self, distance: i64, reveals: i64) -> RuleResult {
        let trade = valuation_trade(&self.data);
        let node_kind = self.node_kind;
        let trace_len = self
            .player
            .get("trace")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let mut rng = SeededRng::new(crate::rlv2::random::keyed(
            self.state, self.current, "rogue_6.scrap-move",
            &format!("{distance}|{node_kind}|{trace_len}"),
        ));
        let Some(items) = inventory_mut(self.current)? else {
            return Ok(());
        };
        for item in items.values_mut() {
            let delta = match item.field_str("id") {
                Some("rogue_6_scrap_G_03") => reveals,
                Some("rogue_6_scrap_G_05") if distance > 0 => rng_below(&mut rng, 15) as i64 - 6,
                Some("rogue_6_scrap_G_10") if distance > 0 => -2,
                Some("rogue_6_scrap_G_14") if distance > 0 => {
                    let Some((cost, gain)) = trade else { continue };
                    if self.player["property"]["gold"].i64_or_zero() < cost {
                        continue;
                    }
                    add_property_i64(self.player, "gold", -cost);
                    run_counter_add(self.state, &["goldSpent"], cost);
                    gain
                }
                Some("rogue_6_scrap_G_15") if node_kind & BATTLE_MASK == 0 => 2,
                Some("rogue_6_scrap_G_16") => distance,
                Some("rogue_6_scrap_G_18") if shop::is_rogue_6_merchant(node_kind) => 10,
                _ => continue,
            };
            add_value(item, delta);
        }
        Ok(())
    }

    fn grant_scrap(&mut self, id: &str) -> RuleResult {
        self.pushes
            .extend(gain(self.state, self.pkg, self.current, id, self.now)?);
        Ok(())
    }

    fn grant_shop_rewards(&mut self) -> RuleResult {
        for buff in effective_buffs(self.pkg, self.current, "node_into_reward") {
            if buff.label_value("node") != Some("BATTLE_SHOP,SCRAP_SHOP") {
                continue;
            }
            if let Some(id) = buff
                .label_value("id")
                .filter(|id| kind(self.pkg, id).is_some())
            {
                self.grant_scrap(id)?;
            }
        }
        Ok(())
    }

    fn use_vehicle(&mut self, inst: &str) -> RuleResult {
        let active = inventory(self.current)
            .and_then(|items| items.get(inst))
            .or_bad_request("所选加工品已不存在")?;
        let id = active
            .field_str("id")
            .or_internal("加工品实例缺少 id")?
            .to_owned();
        let def = move_definition(self.pkg, &id).or_bad_request("加工品定义不存在")?;
        let used = active.field_i64("useCnt").unwrap_or(0);
        let count = def.require_i64("Count")?;
        RuleError::reject_if(used < 0 || used >= count, "加工品已耗尽")?;
        match id.as_str() {
            "rogue_6_scrap_M_09" => {
                let max = self.player["property"]["population"]["max"].i64_or_zero();
                self.player["property"]["population"]["max"] = json!(max.saturating_add(2));
            }
            "rogue_6_scrap_M_10" => add_property_i64(self.player, "gold", 4),
            "rogue_6_scrap_M_12" => {
                let remaining = self.current["module"]["gridZone"]["stepRemain"].i64_or_zero();
                self.current["module"]["gridZone"]["stepRemain"] =
                    json!(remaining.saturating_add(3));
            }
            _ => {}
        }
        if used + 1 == count || has_relic_buff(self.pkg, self.current, "scrap_broken_on_use") {
            self.break_vehicle(inst, &id)?;
        } else {
            scrap_mut(self.current)?["inventory"][inst]["useCnt"] = json!(used + 1);
        }
        run_counter_add(self.state, &["scrapMoves"], 1);
        Ok(())
    }

    fn break_vehicle(&mut self, inst: &str, id: &str) -> RuleResult {
        remove(self.current, inst)?;
        self.pushes.push(broke(id));
        self.pushes.push(vehicle_change());
        for buff in effective_buffs(self.pkg, self.current, "immediate_reward_on_vehicle_broken") {
            let Some(reward) = buff.label_value("id") else {
                continue;
            };
            let count = (buff.num("count").unwrap_or(1.) as i64).clamp(0, 32);
            if reward.starts_with("pool_scrap_") {
                self.pushes.extend(reward_pools::grant_scrap(
                    self.state, self.pkg, self.current, self.now, reward, count,
                    &format!("vehicle-break|{inst}|{reward}"),
                )?);
            } else if kind(self.pkg, reward).is_some() {
                for _ in 0..count {
                    self.grant_scrap(reward)?;
                }
            }
        }
        Ok(())
    }
}
