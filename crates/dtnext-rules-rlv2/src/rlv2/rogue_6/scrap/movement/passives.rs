use std::collections::BTreeSet;

use dtnext_rules_core::prelude::*;

use super::{Movement, BATTLE_MASK};
use crate::rlv2::{
    event_kind, relic_buffs,
    rogue_6::{
        relics, reward_pools,
        scrap::{add_value, broke, first_instance, inventory, inventory_mut, remove, THEME},
    },
    RelicBuff, RogueTables,
};

#[derive(Default)]
struct PassivePlan {
    consumed: Vec<(String, String)>,
    effects: Vec<(String, RelicBuff)>,
}

fn matches_node(filter: i64, kind: i64) -> bool {
    // EVENTS 排除战斗，不能直接按位匹配所有高位节点。
    match filter {
        536_739_583 => true,
        402_521_848 => kind & BATTLE_MASK == 0,
        mask => mask & kind != 0,
    }
}

impl Movement<'_> {
    pub(super) fn trigger_passives(&mut self, vehicle: &str) -> RuleResult {
        match self.node_kind {
            event_kind::RAIN_VIEW => self.reveal_zone()?,
            event_kind::REST if first_instance(self.current, "rogue_6_scrap_P_09").is_some() => {
                self.pushes.extend(reward_pools::grant_scrap(
                    self.state, self.pkg, self.current, self.now, "pool_scrap_3", 1,
                    &format!("vehicle-rest|{vehicle}|{}", self.player["cursor"]),
                )?);
            }
            _ => {}
        }
        let plan = self.collect_passives()?;
        for (inst, id) in plan.consumed {
            remove(self.current, &inst)?;
            self.pushes.push(broke(&id));
        }
        let detail = self
            .pkg
            .rogue_detail(THEME)
            .or_internal("黑流树海主题缺失")?;
        let battling = self.node_kind & BATTLE_MASK != 0;
        for (feature, buff) in plan.effects {
            match buff.key.as_str() {
                "immediate_reward" => {
                    let Some(id) = buff.label_value("id") else {
                        continue;
                    };
                    let count = buff.num("count").unwrap_or(1.) as i64;
                    self.pushes.extend(relics::grant_effect(
                        self.state,
                        self.pkg,
                        &detail,
                        self.current,
                        self.player,
                        id,
                        count,
                        self.now,
                        &format!("passive|{vehicle}|{feature}"),
                    )?);
                }
                "battle_extra_drop" if battling => {
                    crate::ext::ext_set_i64(
                        self.state,
                        &["rlv2", "battle", "scrapExtraRelics"],
                        buff.num("count").unwrap_or(1.) as i64,
                    )?;
                }
                "char_attribute_add" if battling => {
                    if let Some(speed) = buff.num("attack_speed") {
                        add_battle_attack_speed(self.player, speed);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn reveal_zone(&mut self) -> RuleResult {
        let Some(inst) = first_instance(self.current, "rogue_6_scrap_P_07") else {
            return Ok(());
        };
        remove(self.current, &inst)?;
        let zone = self.player["cursor"]["zone"].i64_or_zero();
        let mut revealed = 0_i64;
        if let Some(nodes) = self
            .current
            .pointer_mut(&format!("/map/zones/{zone}/nodes"))
            .and_then(Value::as_object_mut)
        {
            for node in nodes.values_mut() {
                if node.field_i64("visibility") != Some(0) {
                    node["visibility"] = json!(0);
                    revealed += 1;
                }
            }
        }
        if let Some(items) = inventory_mut(self.current)? {
            for item in items
                .values_mut()
                .filter(|item| item.field_str("id") == Some("rogue_6_scrap_G_03"))
            {
                add_value(item, revealed);
            }
        }
        self.pushes.push(broke("rogue_6_scrap_P_07"));
        Ok(())
    }

    fn collect_passives(&self) -> RuleResult<PassivePlan> {
        let mut plan = PassivePlan::default();
        let mut activated = BTreeSet::new();
        for (inst, item) in inventory(self.current).into_iter().flatten() {
            let Some(id) = item.field_str("id") else {
                continue;
            };
            let Some(def) = self.data.dict_record("PassiveScrapData", id) else {
                continue;
            };
            let filter = def
                .enum_value("Node")
                .or_internal("被动加工品节点类型配置无效")?;
            if !matches_node(filter, self.node_kind) || !activated.insert(id) {
                continue;
            }
            let feature = id.replacen("rogue_6_scrap_", "rogue_6_feature_scrap_", 1);
            let Some(buffs) = relic_buffs(self.pkg, THEME, &feature) else {
                continue;
            };
            plan.effects
                .extend(buffs.into_iter().map(|buff| (feature.clone(), buff)));
            if matches!(
                id,
                "rogue_6_scrap_P_01" | "rogue_6_scrap_P_02" | "rogue_6_scrap_P_03"
            ) {
                plan.consumed.push((inst.clone(), id.to_owned()));
            }
        }
        Ok(plan)
    }
}

fn add_battle_attack_speed(player: &mut Value, speed: f64) {
    let mut pending = crate::rlv2::runtime::pending::PendingQueue::take(player);
    let buffs = pending.as_mut_slice().iter_mut()
        .find(|event| event.field_str("type") == Some("BATTLE"))
        .and_then(|battle| battle.pointer_mut("/content/battle/unKeepBuff"))
        .and_then(Value::as_array_mut);
    if let Some(buffs) = buffs {
        buffs.push(json!({
            "key":"char_attribute_add",
            "blackboard":[{"key":"attack_speed","value":speed}],
        }));
    }
    pending.install(player);
}
