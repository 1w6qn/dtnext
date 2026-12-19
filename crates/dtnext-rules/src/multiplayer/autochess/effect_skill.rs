use std::collections::{BTreeMap, BTreeSet};

use rand::{rngs::StdRng, seq::SliceRandom, Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::super::economy::{character_candidates, Character, Economy, ShopGood};
use super::effect_shop::character_tier;
use super::{
    add_coin, band_buffs, band_effect, buffs, garrison, Buff, EffectContext, EffectState,
    PlayerSkillStatus,
};
use super::super::special_preparation::{BattleTactic, PreparationSlot};
use crate::RuleError;

const NO_TARGET: u8 = 0;
const COMMON_CHESS: u8 = 1;
const SHOP_SLOT: u8 = 2;
const MAP_TILE: u8 = 5;
const CHAR: i32 = 0;
const EQUIP: u8 = 1;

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
    pub(super) fn open_directive_choice(
        &mut self,
        context: &EffectContext<'_>,
        economy: &Economy,
    ) -> Result<(), RuleError> {
        let season = context.season;
        let Some(effect) = band_buffs(season, context.band_id)
            .find(|buff| buff.key == "gain_band_skill_from_pool_in_prep")
        else {
            return Ok(());
        };
        let id = effect.text("choice_event")?;
        self.open_skill_choice(context, economy, id, 2, None)
    }

    pub(super) fn open_die_choice(
        &mut self, context: &EffectContext<'_>, economy: &Economy, id: &str, inst_id: i32,
    ) -> Result<(), RuleError> {
        if self.directive_choice.is_some() {
            return Err(RuleError::bad_request("请先完成当前卫戍协议指令选择"));
        }
        self.open_skill_choice(context, economy, id, 3, Some(inst_id))
    }

    fn open_skill_choice(
        &mut self, context: &EffectContext<'_>, economy: &Economy, id: &str,
        count: usize, die: Option<i32>,
    ) -> Result<(), RuleError> {
        let season = context.season;
        let choice = &season["effectChoiceInfoDict"][id];
        if choice["choiceEventId"] != id || choice["choiceType"] != 5 {
            return Err(RuleError::internal("无效的卫戍协议指令选择事件"));
        }
        let bands = season["bandDataListDict"]
            .as_object()
            .ok_or_else(|| RuleError::internal("卫戍协议缺少随机指令来源"))?;
        let current = self
            .resolve_skill(season, context.band_id, context.round, economy)
            .0;
        let multi = context.mode_id.starts_with("mode_multi_");
        let mut pool = BTreeSet::new();
        for (band_id, band) in bands {
            if (die.is_none() && band_id == context.band_id)
                || (!multi && band_id == "band_protect")
                || band["inactiveModeIdList"]
                    .as_array()
                    .is_some_and(|modes| modes.iter().any(|mode| mode == context.mode_id))
            {
                continue;
            }
            let (mut skill_id, _, _) = self.resolve_skill_from(
                season,
                band_effect(season, band_id),
                context.round,
                economy,
            );
            // A locked placeholder can lead to a usable directive. A usable
            // lower level stays in the pool even while its upgrade is pending.
            if !supported_random_directive(season, skill_id) {
                if let Some(unlocked) = season["skillInfoDataDict"][skill_id]["unlockEffectId"]
                    .as_str().filter(|id| !id.is_empty())
                {
                    skill_id = self.resolve_skill_from(season, unlocked, context.round, economy).0;
                }
            }
            if skill_id != current && supported_random_directive(season, skill_id) {
                pool.insert(skill_id);
            }
        }
        let mut pool: Vec<_> = pool.into_iter().collect();
        let seed = (u64::from(self.seed as u32) << 8) | u64::from(context.round);
        let seed = seed ^ 0x736b_696c_6c32 ^ die.map_or(0, |id| u64::from(id as u32) << 32);
        pool.shuffle(&mut StdRng::seed_from_u64(seed));
        if pool.len() < count {
            return Err(RuleError::bad_request("卫戍协议可替换的随机指令不足"));
        }
        self.directive_choice = Some(DirectiveChoice {
            id: id.to_owned(),
            options: pool
                .into_iter()
                .take(count)
                .enumerate()
                .map(|(slot, id)| PreparationSlot {
                    unit_id: id.to_owned(),
                    slot_id: slot as u8,
                    price: 0,
                })
                .collect(),
        });
        Ok(())
    }

    pub(in super::super) fn directive_choice(&self) -> Option<&DirectiveChoice> {
        self.directive_choice.as_ref()
    }

    pub(in super::super) fn pick_directive(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        args: &Value,
    ) -> Result<(), RuleError> {
        let slot = args["slotId"]
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(|| RuleError::bad_request("无效的卫戍协议指令槽位"))?;
        let choice = self
            .directive_choice
            .as_ref()
            .ok_or_else(|| RuleError::bad_request("没有待选的卫戍协议指令"))?;
        let option = choice
            .options
            .iter()
            .find(|option| option.slot_id == slot)
            .ok_or_else(|| RuleError::bad_request("卫戍协议指令选项不存在"))?;
        let mut effects = self.clone();
        let mut next = economy.clone();
        effects.selected_directive = Some(option.unit_id.clone());
        effects.directive_choice = None;
        let band = effects.directive_band(context.season, context.band_id);
        next.reset_promotion_bonuses(context.data, context.season, band)?;
        effects.settle_shop_bonds(context, &mut next)?;
        *self = effects;
        *economy = next;
        Ok(())
    }

    pub(in super::super) fn directive_id<'a>(
        &self,
        season: &'a Value,
        band_id: &str,
        round: u8,
        economy: &Economy,
    ) -> &'a str {
        self.resolve_skill(season, band_id, round, economy).0
    }

    pub fn skill_status<'a>(
        &self,
        season: &'a Value,
        band_id: &str,
        mode_id: &str,
        round: u8,
        economy: &Economy,
    ) -> PlayerSkillStatus<'a> {
        let (id, unlock_progress, unlock_target) =
            self.resolve_skill(season, band_id, round, economy);
        let skill = &season["skillInfoDataDict"][id];
        let count = byte(&skill["skillAvailCount"]);
        // FBO keeps the numeric enum values from the client instead of JSON names.
        let availability = &skill["skillAvailType"];
        let progress = self.directive_progress.get(id).copied().unwrap_or_default();
        let round_uses = self.round_directive_uses.get(id).copied().unwrap_or_default();
        let (used_count, limit) = match (availability.as_i64(), availability.as_str()) {
            (Some(3), _) | (_, Some("COOLDOWN")) => (progress.uses, 0),
            (Some(2), _) | (_, Some("ALL_LIMIT")) => (progress.uses, count),
            (Some(1), _) | (_, Some("ROUND_RESET")) => (round_uses, count),
            _ => (round_uses, 0),
        };
        let growth = buffs(season, id)
            .find(|effect| effect.key == "skill_cost_grow_per_use")
            .and_then(|effect| effect.number("count").ok())
            .unwrap_or(0)
            .saturating_mul(i32::from(progress.uses));
        let cost = i32::from(byte(&skill["skillCost"]))
            .saturating_add(growth)
            .saturating_sub(progress.cost_discount)
            .clamp(0, i32::from(u8::MAX)) as u8;
        let skill_band = skill["bandId"].as_str().unwrap_or(band_id);
        let yan_summons = skill_band == "band_yan2"
            && buffs(season, "bondeffect_yan")
                .find_map(|buff| buff.number("power_bond_char_cnt").ok())
                .is_some_and(|threshold| {
                    economy
                        .bonds
                        .get("yanShip")
                        .is_some_and(|bond| bond.char_cnt >= threshold)
                });
        PlayerSkillStatus {
            id,
            active: (skill["skillType"] == 2 || skill["skillType"] == "ACTIVE")
                && active_skill(season, id).is_some()
                && !yan_summons
                && self.directive_choice.is_none()
                && (economy.special_goods.is_empty() || skill["isUnusableAtSpecialRecruit"] != true)
                && (skill_band != "band_protect"
                    || season["modeDataDict"][mode_id]["modeType"] == "MULTI"
                    || season["modeDataDict"][mode_id]["modeType"] == 2)
                && round >= progress.available_round
                && (limit == 0 || used_count < limit),
            cost,
            used_count,
            limit,
            available_round: progress.available_round,
            unlock_progress,
            unlock_target,
        }
    }

    fn resolve_skill<'a>(
        &self,
        season: &'a Value,
        band_id: &str,
        round: u8,
        economy: &Economy,
    ) -> (&'a str, i32, i32) {
        let effect = self
            .selected_directive
            .as_deref()
            .and_then(|id| season["skillInfoDataDict"].as_object()?.get_key_value(id))
            .map_or_else(|| band_effect(season, band_id), |(id, _)| id.as_str());
        self.resolve_skill_from(season, effect, round, economy)
    }

    fn resolve_skill_from<'a>(
        &self,
        season: &'a Value,
        mut effect: &'a str,
        round: u8,
        economy: &Economy,
    ) -> (&'a str, i32, i32) {
        let mut seen = BTreeSet::new();
        while seen.insert(effect) {
            let skill = &season["skillInfoDataDict"][effect];
            let args = &skill["unlockParam"];
            let target = |index: usize| args[index].as_str()?.parse::<i32>().ok();
            let progress = match skill["unlockType"].as_str() {
                Some("band_skill_load_by_round") => Some((i32::from(round), target(0))),
                Some("band_skill_load_by_shop_lv") => Some((economy.shop_level, target(0))),
                Some("band_skill_load_by_coin_cost") => Some((
                    self.previous_coin_cost.saturating_add(self.round_coin_cost),
                    target(0),
                )),
                Some("band_skill_load_by_bond_act_count") => args[0].as_str().map(|bond| {
                    (
                        economy.bonds.get(bond).map_or(0, |status| status.char_cnt),
                        target(1),
                    )
                }),
                _ => None,
            };
            let Some((progress, Some(target))) = progress else {
                break;
            };
            let Some(unlocked) = skill["unlockEffectId"].as_str().filter(|id| !id.is_empty())
            else {
                break;
            };
            if progress < target {
                return (effect, progress, target);
            }
            effect = unlocked;
        }
        (effect, 0, 0)
    }

    pub(crate) fn use_skill_with_context(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        target_type: u8,
        params: &[i32],
    ) -> Result<(), RuleError> {
        let status = self.skill_status(
            context.season,
            context.band_id,
            context.mode_id,
            context.round,
            economy,
        );
        let skill = &context.season["skillInfoDataDict"][status.id];
        check_available(economy, &status)?;
        let effect = active_skill(context.season, status.id).ok_or_else(unavailable)?;
        let mut next = economy.clone();
        let mut effects = self.clone();
        let mut rng = effects.skill_rng(context.round, status.id);
        effects.spend_skill(&mut next, &status)?;
        match (skill["targetType"].as_str(), target_type, params) {
            (Some("NO_TARGET"), NO_TARGET, []) => {
                effects.use_no_target(context, &mut next, status.id, &effect, &mut rng)?;
            }
            // CommonChessSkillTargetFilter.GetParams in 2.7.92 writes chessType before instId.
            (Some("COMMON_CHESS"), COMMON_CHESS, [CHAR, instance_id]) => {
                let character = next
                    .characters
                    .get(instance_id)
                    .cloned()
                    .ok_or_else(unavailable)?;
                if !next.is_deployed(*instance_id) {
                    return Err(unavailable());
                }
                effects
                    .use_on_character(context, &mut next, &effect, status.id, &character, &mut rng)?;
            }
            (Some("SHOP_SLOT"), SHOP_SLOT, [slot_id]) => {
                if effect.key == "skill_mark_shop_equip_tag" {
                    effects.mark_shop_equipment(context.season, &mut next, &effect, *slot_id)?;
                } else {
                    replace_shop_character(context, &mut next, &effect, *slot_id, &mut rng)?;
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
        if effect.key != "skill_sell_char_bond_layer" {
            effects.resolve_reserve_rewards(context, economy, &mut next)?;
        }
        effects.settle_shop_bonds(context, &mut next)?;
        *self = effects;
        *economy = next;
        Ok(())
    }

    pub(crate) fn use_protection_skill(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        target_type: u8,
        params: &[i32],
        hp_lost: i64,
    ) -> Result<(), RuleError> {
        let status = self.skill_status(
            context.season,
            context.band_id,
            context.mode_id,
            context.round,
            economy,
        );
        check_available(economy, &status)?;
        let effect = active_skill(context.season, status.id)
            .filter(|effect| effect.key == "skill_drop_hp_to_low_gain_coin")
            .ok_or_else(unavailable)?;
        if target_type != NO_TARGET || !params.is_empty() || hp_lost <= 0 {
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
    ) -> Result<(String, i32, u8), RuleError> {
        let status = self.skill_status(
            context.season,
            context.band_id,
            context.mode_id,
            context.round,
            economy,
        );
        let skill = &context.season["skillInfoDataDict"][status.id];
        check_available(economy, &status)?;
        let effect = active_skill(context.season, status.id)
            .filter(|effect| effect.key == "skill_add_pos_effect_enemy")
            .ok_or_else(unavailable)?;
        let [position] = params else {
            return Err(unavailable());
        };
        if target_type != MAP_TILE || !economy.board_cells.battlefield.contains(position) {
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

    fn use_no_target(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        id: &str,
        effect: &Buff<'_>,
        rng: &mut StdRng,
    ) -> Result<(), RuleError> {
        match effect.key {
            "skill_gain_gold_cd_by_gold" => {
                let min = effect.number("mingold")?;
                let max = effect.number("maxgold")?;
                if min <= 0 || max < min || max > i32::from(u8::MAX) {
                    return Err(effect.invalid_parameter("maxgold"));
                }
                let reward = rng.gen_range(min..=max);
                economy.coin = add_coin(economy.coin, reward)?;
                self.progress_mut(id).available_round = context.round.saturating_add(reward as u8);
            }
            "skill_next_equip_buy_discount" => {
                if effect.number("times")? != 1 {
                    return Err(effect.invalid_parameter("times"));
                }
                self.equipment_discount = self
                    .equipment_discount
                    .saturating_add(effect.number("count")?);
            }
            "skill_gain_bond_char" => {
                let bond = effect.text("bond")?;
                let pool = economy.reward_candidates(context, economy.shop_level)?;
                let available: Vec<_> = pool
                    .iter()
                    .filter(|good| economy.intrinsic.has_bond(context.season, &good.chess_id, bond))
                    .collect();
                let count = usize::try_from(effect.number("count")?)
                    .map_err(|_| effect.invalid_parameter("count"))?;
                if count == 0 || available.len() < count {
                    return Err(unavailable());
                }
                for good in available.choose_multiple(rng, count) {
                    grant(context, economy, good)?;
                }
                if buffs(context.season, id).any(|buff| {
                    matches!(
                        buff.key,
                        "skill_cost_round_grow_reset_on_use" | "skill_cost_reduce_on_buy_bond"
                    )
                }) {
                    self.progress_mut(id).cost_discount = 0;
                }
            }
            "skill_take_shop_char" | "skill_gain_all_shop_char" => {
                let mut slots: Vec<_> = economy
                    .goods
                    .iter()
                    .filter(|(_, good)| i32::from(good.chess_type) == CHAR)
                    .map(|(slot, _)| *slot)
                    .collect();
                if slots.is_empty() {
                    return Err(unavailable());
                }
                if effect.key == "skill_take_shop_char" {
                    let count = usize::try_from(effect.number("count")?)
                        .map_err(|_| effect.invalid_parameter("count"))?;
                    slots.shuffle(rng);
                    slots.truncate(count);
                } else {
                    self.progress_mut(id).cost_discount = 0;
                }
                for slot in slots {
                    let good = economy.goods.remove(&slot).ok_or_else(unavailable)?;
                    if effect.key == "skill_gain_all_shop_char" {
                        self.grant_or_defer_character(context, economy, &good.chess_id)?;
                    } else {
                        grant(context, economy, &good)?;
                    }
                }
            }
            "skill_refresh_shop_high_tier"
            | "skill_refresh_shop_bond_char"
            | "skill_refresh_shop_board_char" => {
                let preferred = preferred_refresh(context, economy, effect, rng)?;
                economy.refresh_for_skill(
                    context.data,
                    context.season,
                    context.mode_id,
                    context.squad,
                    &preferred,
                )?;
                self.after_shop_refresh(context.season, context.band_id, context.round, economy)?;
            }
            "skill_change_shop_equip" => economy.refresh_equipment_for_skill(
                context.data,
                context.season,
                context.mode_id,
                context.squad,
            )?,
            _ => return Err(unavailable()),
        }
        Ok(())
    }

    fn use_on_character(
        &mut self,
        context: &EffectContext<'_>,
        economy: &mut Economy,
        effect: &Buff<'_>,
        skill_id: &str,
        character: &Character,
        rng: &mut StdRng,
    ) -> Result<(), RuleError> {
        match effect.key {
            "skill_sell_char_bond_layer" => {
                let tier = character_tier(context.season, &character.chess_id)?;
                self.operate_economy(
                    context,
                    economy,
                    "destroyChess",
                    &json!({
                        "instId": character.inst_id, "chessType": CHAR,
                    }),
                )?;
                let activated: Vec<_> = economy
                    .bonds
                    .iter()
                    .filter(|(_, status)| status.is_active)
                    .map(|(id, _)| id.clone())
                    .collect();
                economy.grant_bond_layers(context.data, context.season, context.mode_id, activated, tier)?;
            }
            "skill_act_bond_grow_garr_cnt" => {
                let bonds: Vec<_> = economy
                    .character_bond_ids(context.season, character)
                    .into_iter()
                    .filter(|id| economy.bonds.get(*id).is_some_and(|status| status.is_active))
                    .collect();
                let layers = effect
                    .number("initial_count")?
                    .min(effect.number("max_count")?);
                economy.grant_bond_layers(context.data, context.season, context.mode_id, bonds, layers)?;
                let skill = &context.season["skillInfoDataDict"][skill_id];
                self.progress_mut(skill_id).available_round = context
                    .round
                    .saturating_add(byte(&skill["skillAvailCount"]));
            }
            "skill_trigger_garr_event" => {
                if effect.text("event")? != "SERVER_GAIN" {
                    return Err(effect.invalid_parameter("event"));
                }
                for _ in 0..effect.number("count")? {
                    garrison::on_gain(context, character, economy, self)?;
                }
            }
            "skill_upgrade_char" => economy.promote_character(
                context.data,
                context.season,
                context.mode_id,
                context.squad,
                character.inst_id,
            )?,
            "skill_copy_char_with_equip" => economy.copy_character_for_skill(
                context.data,
                context.season,
                context.mode_id,
                context.squad,
                character.inst_id,
            )?,
            "skill_layer_limit_grow_round" => {
                self.skill_bond_max_add
                    .insert(character.inst_id, i16::from(context.round));
            }
            "skill_garr_event_extra_exec" => {
                let count = u8::try_from(effect.number("count")?)
                    .map_err(|_| effect.invalid_parameter("count"))?;
                if effect.text("event")? != "SERVER_PREP_FIN" || count == 0 {
                    return Err(effect.invalid_parameter("event"));
                }
                self.extra_preparation_end = Some((character.inst_id, count));
            }
            "skill_mark_char_inst_tag" => {
                self.mark_battle_effect(
                    context.season,
                    effect,
                    character.inst_id,
                    BattleSkillTarget::Character,
                )?;
            }
            "skill_transform_char_up_tier" => {
                let tier = (character_tier(context.season, &character.chess_id)? + 1).min(6);
                let mut candidates = economy.reward_candidates(context, tier)?;
                candidates.retain(|good| {
                    character_tier(context.season, &good.chess_id).ok() == Some(tier)
                        && good.chess_id != normal_character(context.season, &character.chess_id)
                });
                let candidate = candidates.choose(rng).ok_or_else(unavailable)?;
                economy.transform_character_for_skill(
                    context.data,
                    context.season,
                    context.mode_id,
                    context.squad,
                    character.inst_id,
                    &candidate.chess_id,
                )?;
            }
            "skill_remove_gain_bond_char" if effect.number("in_shop")? == 0 => {
                let tier = character_tier(context.season, &character.chess_id)?;
                let bond = effect.text("bond")?;
                let mut candidates = economy.reward_candidates(context, tier)?;
                candidates.retain(|good| economy.intrinsic.has_bond(context.season, &good.chess_id, bond));
                let candidate = candidates.choose(rng).ok_or_else(unavailable)?;
                economy.remove_and_grant_for_skill(
                    context.data,
                    context.season,
                    context.mode_id,
                    context.squad,
                    character.inst_id,
                    &candidate.chess_id,
                )?;
            }
            _ => return Err(unavailable()),
        }
        Ok(())
    }

    pub(super) fn retain_character_targets(&mut self, economy: &Economy) {
        let present = |id: &i32| economy.characters.contains_key(id);
        self.skill_bond_max_add.retain(|id, _| present(id));
        self.extra_preparation_end = self.extra_preparation_end.filter(|(id, _)| present(id));
        self.battle_skill_effects.retain(|effect| {
            effect.target_type != BattleSkillTarget::Character || present(&effect.effect_param)
        });
    }

    pub(crate) fn skill_bond_max_add(&self) -> &BTreeMap<i32, i16> {
        &self.skill_bond_max_add
    }

    pub(crate) fn battle_skill_effects(&self) -> &[BattleSkillEffect] {
        &self.battle_skill_effects
    }

    pub(super) fn activate_seat_tactics(&mut self, economy: &Economy) {
        if self.battle_tactics.is_empty() {
            return;
        }
        let mut bench = 0;
        let mut rows = BTreeMap::<i32, usize>::new();
        for id in economy.characters.keys() {
            let Some(position) = economy.positions.get(id) else { continue };
            let cell = position.position;
            if economy.board_cells.character_bench.contains(&cell) {
                bench += 1;
            } else if economy.board_cells.battlefield.contains(&cell) {
                *rows.entry(cell >> 16).or_default() += 1;
            }
        }
        let largest_row = rows.values().copied().max().unwrap_or(0);
        for (id, tactic) in &self.battle_tactics {
            let active = match *tactic {
                BattleTactic::Global => continue,
                BattleTactic::BenchAtLeast(count) => bench >= count,
                BattleTactic::BenchAtMost(count) => bench <= count,
                BattleTactic::SameRowAtLeast(count) => largest_row >= count,
            };
            if active {
                self.battle_skill_effects.push(BattleSkillEffect {
                    effect_id: id.clone(),
                    effect_param: 0,
                    target_type: BattleSkillTarget::Seat,
                });
            }
        }
    }

    fn mark_battle_effect(
        &mut self,
        season: &Value,
        effect: &Buff<'_>,
        parameter: i32,
        target_type: BattleSkillTarget,
    ) -> Result<(), RuleError> {
        let id = effect.text("tag")?;
        if season["effectInfoDataDict"][id]["effectId"] != id {
            return Err(effect.invalid_parameter("tag"));
        }
        let mark = BattleSkillEffect {
            effect_id: id.to_string(),
            effect_param: parameter,
            target_type,
        };
        if self.battle_skill_effects.contains(&mark) {
            return Err(unavailable());
        }
        self.battle_skill_effects.push(mark);
        Ok(())
    }

    fn mark_shop_equipment(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        effect: &Buff<'_>,
        slot: i32,
    ) -> Result<(), RuleError> {
        let good = economy.goods.get(&slot).ok_or_else(unavailable)?;
        let item = &season["trapChessDataDict"][&good.chess_id];
        // V3_1 uses zero duration for the shop's consumable equipment.
        if good.chess_type != EQUIP
            || item["trapDuration"]
                .as_i64()
                .is_none_or(|duration| duration == 0)
        {
            return Err(unavailable());
        }
        // _ProcessBattleGiveAllEquip resolves effectParam with GetChessIdByIdentifier.
        self.mark_battle_effect(
            season,
            effect,
            good.chess_identifier,
            BattleSkillTarget::Equipment,
        )?;
        economy.goods.remove(&slot);
        Ok(())
    }

    pub(super) fn preparation_bond_triggers(&self, event: &str, inst_id: i32) -> usize {
        match self.extra_preparation_end {
            Some((target, count)) if event == "SERVER_PREP_FIN" && inst_id == target => {
                1 + usize::from(count)
            }
            _ => 1,
        }
    }

    pub(super) fn finish_skill_preparation(
        &mut self,
        season: &Value,
        band_id: &str,
        round: u8,
        economy: &Economy,
    ) -> Result<(), RuleError> {
        let id = self.directive_id(season, band_id, round, economy);
        for effect in buffs(season, id)
            .filter(|effect| effect.key == "skill_cost_round_grow_reset_on_use")
        {
            let progress = self.progress_mut(id);
            progress.cost_discount = progress.cost_discount.saturating_add(effect.number("delta")?);
        }
        Ok(())
    }

    pub(super) fn discount_skill_for_purchase(
        &mut self,
        context: &EffectContext<'_>,
        economy: &Economy,
        purchased: &ShopGood,
    ) -> Result<(), RuleError> {
        let season = context.season;
        let id = self.directive_id(season, context.band_id, context.round, economy);
        for effect in buffs(season, id)
            .filter(|effect| effect.key == "skill_cost_reduce_on_buy_bond")
        {
            if economy.intrinsic.has_bond(season, &purchased.chess_id, effect.text("bond")?) {
                let progress = self.progress_mut(id);
                progress.cost_discount = progress.cost_discount.saturating_add(effect.number("count")?);
            }
        }
        Ok(())
    }

    fn spend_skill(
        &mut self,
        economy: &mut Economy,
        status: &PlayerSkillStatus<'_>,
    ) -> Result<(), RuleError> {
        let cost = i32::from(status.cost);
        economy.spend(cost)?;
        self.round_coin_cost = self.round_coin_cost.saturating_add(cost);
        let progress = self.progress_mut(status.id);
        progress.uses = progress.uses.saturating_add(1);
        let uses = self.round_directive_uses.entry(status.id.to_owned()).or_default();
        *uses = uses.saturating_add(1);
        Ok(())
    }

    fn progress_mut(&mut self, id: &str) -> &mut DirectiveProgress {
        self.directive_progress.entry(id.to_owned()).or_default()
    }

    fn skill_rng(&self, round: u8, id: &str) -> StdRng {
        let uses = self.directive_progress.get(id).map_or(0, |progress| progress.uses);
        let seed = (u64::from(self.seed as u32) << 16)
            | (u64::from(round) << 8)
            | u64::from(uses);
        StdRng::seed_from_u64(seed)
    }
}

fn preferred_refresh(
    context: &EffectContext<'_>,
    economy: &Economy,
    effect: &Buff<'_>,
    rng: &mut StdRng,
) -> Result<Vec<ShopGood>, RuleError> {
    let tier = if effect.key == "skill_refresh_shop_high_tier" {
        economy
            .shop_level
            .saturating_add(effect.number("lv_up")?)
            .min(6)
    } else {
        economy.shop_level
    };
    let mut candidates = pool(context, tier)?;
    economy.retain_shop_candidates(context, &mut candidates, true)?;
    match effect.key {
        "skill_refresh_shop_high_tier" => {
            candidates
                .retain(|good| character_tier(context.season, &good.chess_id).ok() == Some(tier));
        }
        "skill_refresh_shop_bond_char" => {
            let bond = effect.text("bond")?;
            candidates.retain(|good| economy.intrinsic.has_bond(context.season, &good.chess_id, bond));
        }
        "skill_refresh_shop_board_char" => {
            let deployed: BTreeSet<_> = economy
                .characters
                .values()
                .filter(|unit| economy.is_deployed(unit.inst_id))
                .map(|unit| normal_character(context.season, &unit.chess_id))
                .collect();
            candidates.retain(|good| deployed.contains(good.chess_id.as_str()));
        }
        _ => return Err(unavailable()),
    }
    candidates.shuffle(rng);
    if effect.key != "skill_refresh_shop_board_char" {
        let count = usize::try_from(effect.number("count")?)
            .map_err(|_| effect.invalid_parameter("count"))?;
        candidates.truncate(count);
    }
    Ok(candidates)
}

fn replace_shop_character(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effect: &Buff<'_>,
    slot: i32,
    rng: &mut StdRng,
) -> Result<(), RuleError> {
    let original = economy.goods.get(&slot).ok_or_else(unavailable)?;
    if i32::from(original.chess_type) != CHAR {
        return Err(unavailable());
    }
    let tier = character_tier(context.season, &original.chess_id)?;
    let mut candidates = pool(context, tier)?;
    economy.retain_shop_candidates(context, &mut candidates, false)?;
    match effect.key {
        "skill_transform_char_same_tier" => candidates
            .retain(|good| character_tier(context.season, &good.chess_id).ok() == Some(tier)),
        "skill_remove_gain_bond_char" if effect.number("in_shop")? == 1 => {
            let bond = effect.text("bond")?;
            candidates.retain(|good| economy.intrinsic.has_bond(context.season, &good.chess_id, bond));
        }
        _ => return Err(unavailable()),
    }
    candidates.retain(|good| good.chess_id != original.chess_id);
    let mut replacement = candidates.choose(rng).cloned().ok_or_else(unavailable)?;
    replacement.slot_id = slot;
    replacement.is_frozen = original.is_frozen;
    economy.goods.insert(slot, replacement);
    Ok(())
}

fn supported_random_directive(season: &Value, id: &str) -> bool {
    let kind = &season["skillInfoDataDict"][id]["skillType"];
    if *kind == 2 || *kind == "ACTIVE" {
        return active_skill(season, id).is_some();
    }
    // PC 2.8.01 gathers the transmitted skill-status ID as a native rune
    // even when the directive is passive. The client applies Field Medicine
    // from that ID; emitting another battle effect could spawn it twice.
    (*kind == 1 || *kind == "PASSIVE")
        && id == "aceffect_band_61"
        && buffs(season, id).any(|effect| effect.key == "auto_chess_change_map")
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

fn check_available(economy: &Economy, status: &PlayerSkillStatus<'_>) -> Result<(), RuleError> {
    if !status.active || economy.coin < i32::from(status.cost) {
        return Err(unavailable());
    }
    Ok(())
}

fn grant(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    good: &ShopGood,
) -> Result<(), RuleError> {
    economy.grant_character(
        context.data,
        context.season,
        context.mode_id,
        context.squad,
        &good.chess_id,
    )
}

fn pool(context: &EffectContext<'_>, tier: i32) -> Result<Vec<ShopGood>, RuleError> {
    character_candidates(
        context.data,
        context.season,
        context.mode_id,
        context.squad,
        tier,
    )
}

fn normal_character<'a>(season: &'a Value, chess_id: &'a str) -> &'a str {
    season["chessNormalIdLookupDict"][chess_id]
        .as_str()
        .unwrap_or(chess_id)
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
