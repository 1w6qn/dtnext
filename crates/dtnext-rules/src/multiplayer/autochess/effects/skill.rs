mod battle;
mod character;
mod choice;
mod progress;
mod shop;

use super::super::economy::{normal_id, Character, Economy, RecruitSource, ShopGood};
use super::super::special_preparation::{BattleTactic, PreparationSlot};
use super::shop::character_tier;
use super::{
    add_coin, advance_skill, band_buffs, band_effect, buffs, garrison, unlocked_effect, Buff,
    EffectContext, EffectState, PlayerSkillStatus,
};
use dtnext_rules_core::prelude::*;
use rand::{rngs::StdRng, seq::SliceRandom, Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const NO_TARGET: u8 = 0;
const COMMON_CHESS: u8 = 1;
const SHOP_SLOT: u8 = 2;
const MAP_TILE: u8 = 5;
const CHAR: i32 = 0;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub(super) struct DirectiveProgress {
    uses: u8,
    available_round: u8,
    cost_discount: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BattleSkillEffect {
    effect_id: String,
    effect_param: i32,
    target_type: BattleSkillTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum BattleSkillTarget {
    Seat,
    Character,
    Tile,
    Equipment,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in super::super) struct DirectiveChoice {
    id: String,
    options: Vec<PreparationSlot>,
}

impl EffectState {
    fn available_skill<'a>(
        &self,
        context: &EffectContext<'a>,
        economy: &Economy,
    ) -> RuleResult<(PlayerSkillStatus<'a>, Buff<'a>)> {
        let status = self.skill_status(
            context.season,
            context.band_id,
            context.mode_id,
            context.round,
            economy,
        );
        if !status.active || economy.coin < i32::from(status.cost) {
            return Err(unavailable());
        }
        let effect = active_skill(context.season, status.id).ok_or_else(unavailable)?;
        Ok((status, effect))
    }

    pub(crate) fn use_skill_with_context(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        target_type: u8,
        params: &[i32],
    ) -> RuleResult {
        let (status, effect) = self.available_skill(context, economy)?;
        let skill = &context.season["skillInfoDataDict"][status.id];
        let mut next = economy.clone();
        let mut effects = self.clone();
        let mut rng = effects.skill_rng(context.round, status.id);
        effects.spend_skill(&mut next, &status)?;
        match (skill["targetType"].as_str(), target_type, params) {
            (Some("NO_TARGET"), NO_TARGET, []) => {
                effects.use_no_target(context, &mut next, status.id, &effect, &mut rng)?;
            }
            // 2.7.92 的 CommonChessSkillTargetFilter.GetParams 先写 chessType，再写 instId。
            (Some("COMMON_CHESS"), COMMON_CHESS, [CHAR, instance_id]) => {
                let character = next
                    .characters
                    .get(instance_id)
                    .cloned()
                    .ok_or_else(unavailable)?;
                if !next.is_deployed(*instance_id) {
                    return Err(unavailable());
                }
                effects.use_on_character(
                    context, &mut next, &effect, status.id, &character, &mut rng,
                )?;
            }
            (Some("SHOP_SLOT"), SHOP_SLOT, [slot_id]) => {
                if effect.key == "skill_mark_shop_equip_tag" {
                    effects.mark_shop_equipment(context.season, &mut next, &effect, *slot_id)?;
                } else {
                    shop::replace_shop_character(context, &mut next, &effect, *slot_id, &mut rng)?;
                }
            }
            (Some("MAP_TILE"), MAP_TILE, [position])
                if effect.key == "skill_mark_pos_grow_use_cnt" =>
            {
                if !next.board_cells.battlefield.contains(position) {
                    return Err(unavailable());
                }
                effects.mark_battle_effect(
                    context.season,
                    &effect,
                    *position,
                    BattleSkillTarget::Tile,
                )?;
            }
            _ => return Err(unavailable()),
        }
        // 卖出已在经营动作中处理过一次整备区奖励。
        self.commit_shop(
            context,
            economy,
            effects,
            next,
            effect.key != "skill_sell_char_bond_layer",
        )
    }

    pub(crate) fn use_protection_skill(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        target_type: u8,
        params: &[i32],
        hp_lost: i64,
    ) -> RuleResult {
        let (status, effect) = self.available_skill(context, economy)?;
        if effect.key != "skill_drop_hp_to_low_gain_coin"
            || target_type != NO_TARGET
            || !params.is_empty()
            || hp_lost <= 0
        {
            return Err(unavailable());
        }
        let cap = effect.number("max_count")?;
        if cap < 0 {
            return Err(effect.invalid_parameter("max_count"));
        }
        let reward = hp_lost.min(i64::from(cap)) as i32;
        let coin = add_coin(economy.coin - i32::from(status.cost), reward)?;
        self.spend_skill(economy, &status)?;
        economy.coin = coin;
        Ok(())
    }

    pub(crate) fn use_treasure_skill(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        target_type: u8,
        params: &[i32],
    ) -> RuleResult<(String, i32, u8)> {
        let (status, effect) = self.available_skill(context, economy)?;
        let skill = &context.season["skillInfoDataDict"][status.id];
        let [position] = params else {
            return Err(unavailable());
        };
        if effect.key != "skill_add_pos_effect_enemy"
            || target_type != MAP_TILE
            || !economy.board_cells.battlefield.contains(position)
        {
            return Err(unavailable());
        }
        let id = effect.text("enemy_id")?;
        if context.season["enemyRewardTypeDict"][id] != "enemy_alive" {
            return Err(effect.invalid_parameter("enemy_id"));
        }
        let coin =
            u8::try_from(effect.number("coin")?).map_err(|_| effect.invalid_parameter("coin"))?;
        self.spend_skill(economy, &status)?;
        self.progress_mut(status.id).available_round = context
            .round
            .saturating_add(byte(&skill["skillAvailCount"]));
        Ok((id.to_owned(), *position, coin))
    }
}

fn active_skill<'a>(season: &'a Value, id: &str) -> Option<Buff<'a>> {
    buffs(season, id).find(|effect| {
        matches!(
            effect.key,
            "skill_gain_gold_cd_by_gold"
                | "skill_next_equip_buy_discount"
                | "skill_gain_bond_char"
                | "skill_take_shop_char"
                | "skill_gain_all_shop_char"
                | "skill_sell_char_bond_layer"
                | "skill_act_bond_grow_garr_cnt"
                | "skill_trigger_garr_event"
                | "skill_upgrade_char"
                | "skill_transform_char_same_tier"
                | "skill_refresh_shop_high_tier"
                | "skill_refresh_shop_bond_char"
                | "skill_refresh_shop_board_char"
                | "skill_drop_hp_to_low_gain_coin"
                | "skill_layer_limit_grow_round"
                | "skill_garr_event_extra_exec"
                | "skill_copy_char_with_equip"
                | "skill_change_shop_equip"
                | "skill_mark_char_inst_tag"
                | "skill_mark_pos_grow_use_cnt"
                | "skill_mark_shop_equip_tag"
                | "skill_add_pos_effect_enemy"
                | "skill_transform_char_up_tier"
                | "skill_remove_gain_bond_char"
        )
    })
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
