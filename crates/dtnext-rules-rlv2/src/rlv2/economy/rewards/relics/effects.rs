use dtnext_rules_core::prelude::*;

use super::{Grant, RunRewards};
use crate::rlv2::{
    add_hp, add_property_i64,
    buffs::{ImmediateEffect, RewardTarget},
    dice, push, random, rogue_2_combat, rogue_5_copper, rogue_5_mechanics, rogue_6_relics,
    roguelike_item_type, RelicBuff, SeededRng,
};

impl Grant<'_, '_> {
    pub(in crate::rlv2::economy::rewards) fn activate_virtues(
        &mut self,
        virtues: Vec<String>,
    ) -> RuleResult {
        for id in virtues {
            let rows = self
                .run
                .detail
                .dict_record("SquadBuffData", &id)
                .and_then(|row| row.list("Buffs"))
                .ok_or_else(|| RuleError::internal(format!("启示 {id} 缺少效果定义")))?;
            let buffs = rows
                .records()
                .map(RelicBuff::from_record)
                .collect::<Option<Vec<_>>>()
                .or_internal("启示效果配置无效")?;
            self.execute_effects(&id, "squad", &buffs)?;
            // 新建探索没有前一帧快照，按原包顺序在所有衍生奖励之后提示本条启示。
            if self.player["state"] == "INIT" {
                self.pushes
                    .push(push::message("rlv2GotSquadBuff", json!({"idList":[id]})));
            }
        }
        Ok(())
    }

    pub(super) fn execute_effects(
        &mut self,
        id: &str,
        slot: &str,
        buffs: &[RelicBuff],
    ) -> RuleResult {
        let RunRewards {
            pkg,
            theme,
            detail,
            now,
            ..
        } = self.run;
        for (ordinal, buff) in buffs.iter().enumerate() {
            // 天途区域奖励和通宝投出效果由对应阶段处理。
            if theme == "rogue_5"
                && (buff.label_value("zone_type").is_some()
                    || buff.label_value("trig_type").is_some())
            {
                continue;
            }
            match ImmediateEffect::read(buff)? {
                Some(ImmediateEffect::Reward(RewardTarget::Item(item), count)) => {
                    self.secondary(item, count)?
                }
                Some(ImmediateEffect::Reward(RewardTarget::Pool(pool), count)) => {
                    let source = format!("relic-gain|{slot}|{id}|{ordinal}");
                    let mut rng =
                        SeededRng::new(random::keyed(self.state, self.current, theme, &source));
                    self.award_pool(pool, count, &mut rng)?;
                }
                Some(ImmediateEffect::Cost(item, count)) if item == id && count > 0 => {
                    // 组合分队已经入包，只移除当前这份原分队。
                    if let Some(relics) = self.current["inventory"]["relic"].as_object_mut() {
                        relics.remove(slot);
                    }
                }
                Some(ImmediateEffect::Cost(item, count)) => self.cost(item, count)?,
                Some(ImmediateEffect::Cover(item, count)) => {
                    if roguelike_item_type(detail, item) != Some("HP") {
                        return Err(RuleError::internal(format!("未配置物品 {item} 的覆盖规则")));
                    }
                    self.player["property"]["hp"] = json!({"current":count, "max":count});
                }
                Some(ImmediateEffect::Convert { from, to }) => self.convert(from, to)?,
                None => match (theme, buff.key.as_str()) {
                    ("rogue_2", "immediate_mutation") => dice::grant_immediate_mutation(
                        self.state,
                        pkg,
                        detail,
                        self.current,
                        id,
                    )?,
                    ("rogue_2", "immediate_virtue") => {
                        let count = buff.num("count").or_internal("美德奖励缺少数量")?;
                        let virtues = dice::grant_immediate_virtues(
                            self.state,
                            detail,
                            self.current,
                            id,
                            count as usize,
                        );
                        self.activate_virtues(virtues)?;
                    }
                    ("rogue_2", "upgrade_dice") => rogue_2_combat::upgrade_dice(pkg, self.current),
                    ("rogue_5", "wrath_pacify") => {
                        rogue_5_copper::pacify(self.state, pkg, self.current)?
                    }
                    ("rogue_6", _) => self.pushes.extend(rogue_6_relics::apply_effect(
                        self.state,
                        pkg,
                        detail,
                        self.current,
                        self.player,
                        id,
                        now,
                        buff,
                    )?),
                    _ => {}
                },
            }
        }
        Ok(())
    }

    fn cost(&mut self, id: &str, count: i64) -> RuleResult {
        let kind = roguelike_item_type(self.run.detail, id)
            .ok_or_else(|| RuleError::internal(format!("即时消耗物品 {id} 缺少原包定义")))?;
        // 黑流的探险者状态由救援剧情维护，不是背包中的可消耗道具。
        if kind == "FEATURE" && id == "rogue_6_feature_adventurer_dead_1" {
            return Ok(());
        }
        let paid = match kind {
            "GOLD" | "POPULATION" => count.min(self.balance(kind, id).unwrap_or(0).max(0)),
            _ => count,
        };
        self.secondary(id, paid.saturating_neg())
    }

    fn convert(&mut self, from: &str, to: &str) -> RuleResult {
        let detail = self.run.detail;
        let (key, reserve) = match (
            roguelike_item_type(detail, from),
            roguelike_item_type(detail, to),
        ) {
            (Some("HP"), Some("SHIELD")) => ("current", 1),
            (Some("HPMAX"), Some("SHIELD")) => ("max", 0),
            _ => {
                return Err(RuleError::internal(format!(
                    "缺少资源转换规则 {from} -> {to}"
                )))
            }
        };
        let transfer = self.player["property"]["hp"][key]
            .i64_or_zero()
            .saturating_sub(reserve)
            .max(0);
        add_hp(self.player, key, -transfer);
        add_property_i64(self.player, "shield", transfer);
        Ok(())
    }

    pub(super) fn multiply_items(&mut self, id: &str, now: i64) -> RuleResult {
        let RunRewards { pkg, detail, .. } = self.run;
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
}
