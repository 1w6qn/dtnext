use rand::{rngs::StdRng, Rng, SeedableRng};
use serde_json::{json, Value};

use super::super::economy::Economy;
use super::{add_coin, band_effect, buffs, EffectContext, EffectState, PlayerSkillStatus};
use crate::RuleError;

impl EffectState {
    pub fn skill_status<'a>(
        &self,
        season: &'a Value,
        band_id: &str,
        round: u8,
    ) -> PlayerSkillStatus<'a> {
        let id = band_effect(season, band_id);
        let skill = &season["skillInfoDataDict"][id];
        let cost = byte(&skill["skillCost"]);
        let rule = active_skill(season, id).map(|buff| buff.key);
        let cooldown_based = rule == Some("skill_gain_gold_cd_by_gold");
        let limit = if cooldown_based {
            0
        } else {
            byte(&skill["skillAvailCount"])
        };
        let used = if cooldown_based {
            self.skill_uses
        } else {
            self.round_skill_uses
        };
        PlayerSkillStatus {
            id,
            active: rule.is_some()
                && round >= self.skill_available_round
                && (limit == 0 || used < limit),
            cost,
            used_count: used,
            limit,
            available_round: self.skill_available_round,
            ..PlayerSkillStatus::default()
        }
    }

    pub(crate) fn use_skill_with_context(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        target_type: u8,
        params: &[i32],
    ) -> Result<(), RuleError> {
        let status = self.skill_status(context.season, context.band_id, context.round);
        let Some(effect) = active_skill(context.season, status.id) else {
            return Err(unavailable());
        };
        if effect.key != "skill_sell_char_bond_layer" {
            return self.use_skill(
                context.season,
                context.band_id,
                economy,
                context.round,
                target_type,
                params,
            );
        }
        let [instance_id] = params else {
            return Err(unavailable());
        };
        if target_type != 1 {
            return Err(unavailable());
        }
        check_available(context.season, economy, &status)?;
        let unit = economy
            .characters
            .get(instance_id)
            .ok_or_else(unavailable)?;
        let normal = context.season["chessNormalIdLookupDict"][&unit.chess_id]
            .as_str()
            .unwrap_or(&unit.chess_id);
        let tier = context.season["charShopChessDatas"][normal]["chessLevel"]
            .as_i64()
            .and_then(|value| i32::try_from(value).ok())
            .filter(|tier| (1..=6).contains(tier))
            .ok_or_else(|| RuleError::internal("缺少卫戍协议干员等阶"))?;
        let mut next = economy.clone();
        let mut effects = self.clone();
        effects.spend_skill(&mut next, status.cost);
        effects.operate_economy(
            context,
            &mut next,
            "destroyChess",
            &json!({
                "instId": instance_id, "chessType": 0,
            }),
        )?;
        let activated: Vec<_> = next
            .bonds
            .iter()
            .filter(|(_, status)| status.is_active)
            .map(|(id, _)| id.clone())
            .collect();
        next.grant_bond_layers(context.season, &activated, tier)?;
        effects.reprice_shop(context.season, context.band_id, &mut next)?;
        *self = effects;
        *economy = next;
        Ok(())
    }

    fn use_skill(
        &mut self,
        season: &Value,
        band_id: &str,
        economy: &mut Economy,
        round: u8,
        target_type: u8,
        params: &[i32],
    ) -> Result<(), RuleError> {
        let status = self.skill_status(season, band_id, round);
        if target_type != 0 || !params.is_empty() {
            return Err(unavailable());
        }
        check_available(season, economy, &status)?;
        let Some(effect) = active_skill(season, status.id) else {
            return Err(unavailable());
        };
        let mut next = economy.clone();
        let mut effects = self.clone();
        effects.spend_skill(&mut next, status.cost);
        match effect.key {
            "skill_gain_gold_cd_by_gold" => {
                let min = effect.number("mingold")?;
                let max = effect.number("maxgold")?;
                if min <= 0 || max < min || max > i32::from(u8::MAX) {
                    return Err(effect.invalid_parameter("maxgold"));
                }
                let seed = (u64::from(self.seed as u32) << 16)
                    | (u64::from(round) << 8)
                    | u64::from(self.skill_uses);
                let reward = StdRng::seed_from_u64(seed).gen_range(min..=max);
                next.coin = add_coin(next.coin, reward)?;
                effects.skill_available_round = round.saturating_add(reward as u8);
            }
            "skill_next_equip_buy_discount" => {
                if effect.number("times")? != 1 {
                    return Err(effect.invalid_parameter("times"));
                }
                effects.equipment_discount = effects
                    .equipment_discount
                    .saturating_add(effect.number("count")?);
                effects.reprice_shop(season, band_id, &mut next)?;
            }
            _ => return Err(unavailable()),
        }
        *self = effects;
        *economy = next;
        Ok(())
    }

    fn spend_skill(&mut self, economy: &mut Economy, cost: u8) {
        let cost = i32::from(cost);
        economy.coin -= cost;
        self.round_coin_cost = self.round_coin_cost.saturating_add(cost);
        self.skill_uses = self.skill_uses.saturating_add(1);
        self.round_skill_uses = self.round_skill_uses.saturating_add(1);
    }
}

fn active_skill<'a>(season: &'a Value, id: &str) -> Option<super::Buff<'a>> {
    buffs(season, id).find(|effect| {
        matches!(
            effect.key,
            "skill_gain_gold_cd_by_gold"
                | "skill_next_equip_buy_discount"
                | "skill_sell_char_bond_layer"
        )
    })
}

fn check_available(
    season: &Value,
    economy: &Economy,
    status: &PlayerSkillStatus<'_>,
) -> Result<(), RuleError> {
    let blocked_by_recruitment = !economy.special_goods.is_empty()
        && season["skillInfoDataDict"][status.id]["isUnusableAtSpecialRecruit"] == true;
    if !status.active || economy.coin < i32::from(status.cost) || blocked_by_recruitment {
        return Err(unavailable());
    }
    Ok(())
}

fn unavailable() -> RuleError {
    RuleError::bad_request("卫戍协议策略当前不可用")
}

fn byte(value: &Value) -> u8 {
    value
        .as_u64()
        .and_then(|number| u8::try_from(number).ok())
        .unwrap_or(0)
}
