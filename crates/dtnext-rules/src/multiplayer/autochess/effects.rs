use std::collections::{BTreeMap, BTreeSet};

use rand::{rngs::StdRng, Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::economy::{BondStatus, Character, Economy, ShopGood};
use super::special_preparation::BattleTactic;
use super::AutoChessData;
use crate::RuleError;

const MAX_BOND_LAYERS: i32 = 999;
const MAX_COIN: i32 = u8::MAX as i32;
const FIXED_ROUND_REWARD: &str = "preparation_start_gain_chess_from_round";

pub(super) fn fixed_strategy_characters<'a>(
    season: &'a Value,
    band_id: &str,
) -> impl Iterator<Item = Result<&'a str, RuleError>> {
    band_buffs(season, band_id)
        .filter(|buff| buff.key == FIXED_ROUND_REWARD)
        .filter_map(|buff| match buff.text("type") {
            Ok("char") => Some(buff.text("chess")),
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        })
}
const COIN_JAR_EFFECT: &str = "equip_destory_gain_coin";

pub(super) fn is_coin_jar(season: &Value, chess_id: &str) -> bool {
    season["trapChessDataDict"][chess_id]["effectId"].as_str()
        .is_some_and(|effect| buffs(season, effect).any(|row| row.key == COIN_JAR_EFFECT))
}

#[path = "garrison.rs"]
mod garrison;

#[path = "effect_shop.rs"]
mod effect_shop;
pub(crate) use effect_shop::EffectContext;
#[path = "effect_skill.rs"]
mod effect_skill;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BondLayerChange {
    pub temporary: bool,
    pub bond_identifier: u8,
    pub add_count: i16,
    pub total_count: i16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct BondReceipt {
    source: i32,
    changes: Vec<BondLayerChange>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectState {
    seed: i32,
    carry_coin: i32,
    next_coin: i32,
    purchase_bonus_coin: i32,
    round_refreshes: u32,
    directive_progress: BTreeMap<String, effect_skill::DirectiveProgress>,
    selected_directive: Option<String>,
    directive_choice: Option<effect_skill::DirectiveChoice>,
    round_directive_uses: BTreeMap<String, u8>,
    previous_coin_cost: i32,
    skill_bond_max_add: BTreeMap<i32, i16>,
    extra_preparation_end: Option<(i32, u8)>,
    battle_skill_effects: Vec<effect_skill::BattleSkillEffect>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) battle_tactics: BTreeMap<String, BattleTactic>,
    equipment_discount: i32,
    next_round_income_bonus: i32,
    strategy_bond_purchases: i32,
    strategy_equipment_progress: i32,
    strategy_upgrade_progress: i32,
    strategy_sale_swaps: i32,
    strategy_manual_refreshes: i32,
    peak_bond_layers: BTreeMap<String, i32>,
    earned_traits: BTreeMap<String, i32>,
    overflow_rewards: Vec<String>,
    round_coin_cost: i32,
    round_gained_characters: i32,
    bond_receipts: BTreeMap<i16, BondReceipt>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSkillStatus<'a> {
    pub id: &'a str,
    pub active: bool,
    pub cost: u8,
    pub used_count: u8,
    pub limit: u8,
    pub available_round: u8,
    pub unlock_progress: i32,
    pub unlock_target: i32,
}

impl EffectState {
    // Strategy (identity, HP and recurring choices) survives a die roll.
    // Passive rules, just like the skill button, follow the equipped directive.
    pub(super) fn directive_band<'a>(&self, season: &'a Value, strategy: &'a str) -> &'a str {
        self.selected_directive.as_deref()
            .and_then(|id| season["skillInfoDataDict"][id]["bandId"].as_str())
            .filter(|id| !id.is_empty())
            .unwrap_or(strategy)
    }
    pub fn new(seed: i32) -> Self {
        Self {
            seed,
            ..Self::default()
        }
    }

    pub(super) fn reset_battle_bond_receipts(&mut self) {
        self.bond_receipts.clear();
    }

    pub(super) fn global_battle_effects(&self) -> Vec<&str> {
        self.battle_tactics.iter()
            .filter_map(|(id, tactic)| matches!(tactic, BattleTactic::Global).then_some(id.as_str()))
            .collect()
    }

    pub fn begin_round(
        &mut self,
        season: &Value,
        band_id: &str,
        round: u8,
        mut base_income: i32,
    ) -> Result<i32, RuleError> {
        let band_id = self.directive_band(season, band_id);
        for buff in band_buffs(season, band_id).filter(|row| row.key == "give_coin_in_round") {
            if buff.number("round")? == i32::from(round) {
                base_income = buff.number("coin")?;
            }
        }
        let income = add_coin(
            add_coin(add_coin(base_income, self.carry_coin)?, self.next_coin)?,
            self.next_round_income_bonus,
        )?;
        self.carry_coin = 0;
        self.next_coin = 0;
        self.purchase_bonus_coin = 0;
        self.round_refreshes = 0;
        self.round_directive_uses.clear();
        self.skill_bond_max_add.clear();
        self.extra_preparation_end = None;
        self.battle_skill_effects.clear();
        self.strategy_bond_purchases = 0;
        self.strategy_sale_swaps = 0;
        self.strategy_manual_refreshes = 0;
        self.previous_coin_cost = self.previous_coin_cost.saturating_add(self.round_coin_cost);
        self.round_coin_cost = 0;
        self.round_gained_characters = 0;
        self.bond_receipts.clear();
        Ok(income)
    }

    pub fn credit_next_round(&mut self, coin: i32) -> Result<(), RuleError> {
        if coin < 0 {
            return Err(RuleError::internal("卫戍协议下回合资金奖励无效"));
        }
        self.next_coin = self.next_coin.saturating_add(coin).min(MAX_COIN);
        Ok(())
    }

    pub(super) fn carried_funds(&self) -> i32 {
        self.carry_coin
    }

    pub(crate) fn grant_preparation_rewards(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        band_id: &str,
        mode_id: &str,
        squad: &Value,
        economy: &mut Economy,
        round: u8,
    ) -> Result<(), RuleError> {
        let mut prepared = economy.clone();
        let mut effects = self.clone();
        let context = EffectContext {
            data,
            season,
            mode_id,
            squad,
            band_id,
            round,
        };
        effects.retry_reward_characters(&context, &mut prepared)?;
        effects.retry_reward_equipment(season, &mut prepared)?;
        let band_id = self.directive_band(season, band_id);
        for buff in band_buffs(season, band_id).filter(|row| {
            matches!(
                row.key,
                FIXED_ROUND_REWARD | "prep_start_gain_chess_from_pool_in_round" | "prep_start_random_equip_in_round"
            )
        }) {
            if buff.number("round")? != i32::from(round) {
                continue;
            }
            if buff.key == "prep_start_random_equip_in_round" {
                let tier = prepared.shop_level;
                if let Some(chess) = prepared.draw_reward_equipment(data, season, mode_id, squad, tier)? {
                    effects.grant_selected_equipment(season, &mut prepared, &chess)?;
                }
                continue;
            }
            let count = buff.number("count")?;
            let kind = buff.text("type")?;
            if buff.key == FIXED_ROUND_REWARD {
                if !(1..=16).contains(&count) {
                    return Err(buff.invalid_parameter("count"));
                }
                let chess = buff.text("chess")?;
                for _ in 0..count {
                    match kind {
                        "char" => effects.grant_or_defer_character(&context, &mut prepared, chess)?,
                        "equip" => effects.grant_fixed_equipment(season, &mut prepared, chess)?,
                        _ => return Err(buff.invalid_parameter("type")),
                    }
                }
                continue;
            }
            let pool = buff.text("pool")?;
            let tier = effect_shop::reward_tier(pool)
                .ok_or_else(|| RuleError::internal("卫戍协议干员奖励池无效"))?;
            if kind != "char" || count <= 0 {
                return Err(RuleError::internal("卫戍协议回合奖励无效"));
            }
            let mut candidates = prepared.reward_candidates(&context, tier)?;
            candidates.retain(|good| effect_shop::character_tier(season, &good.chess_id).ok() == Some(tier));
            effects.grant_random_recruits(&context, &mut prepared, &candidates, count)?;
        }
        effects.open_directive_choice(&context, &prepared)?;
        effects.grant_round_recruits(&context, &mut prepared)?;
        garrison::start_round(&context, &mut prepared, &mut effects)?;
        // A round-start promotion can make space after the initial retry.
        effects.retry_reward_characters(&context, &mut prepared)?;
        effects.retry_reward_equipment(season, &mut prepared)?;
        effects.on_new_characters(&context, economy, &mut prepared)?;
        prepared.refresh_item_bonds(&context)?;
        let mut bonds = prepared.bonds.clone();
        garrison::preparation_bonds(season, &prepared, &mut bonds, "SERVER_PREP_START", &effects)?;
        prepared.bonds = bonds;
        effects.settle_shop_bonds(&context, &mut prepared)?;
        *economy = prepared;
        *self = effects;
        Ok(())
    }

    pub fn end_preparation(
        &mut self,
        season: &Value,
        version_id: &str,
        band_id: &str,
        economy: &mut Economy,
        round: u8,
    ) -> Result<(), RuleError> {
        let band_id = self.directive_band(season, band_id);
        let mut carry = 0;
        for buff in band_buffs(season, band_id).filter(|row| row.key == "coin_carry_over") {
            let threshold = buff.number("capital")?;
            let interest = if economy.coin >= threshold {
                buff.number("interest")?.min(buff.number("max")?)
            } else {
                0
            };
            carry = add_coin(economy.coin, interest)?;
        }

        let mut bonds = economy.bonds.clone();
        for carrier in economy.characters.values() {
            let mut layers = 0;
            for item in carrier.equip_inst_ids.iter().filter_map(|id| economy.equipment.get(id)) {
                if let Some(effect) = buffs(season,
                    season["trapChessDataDict"][&item.chess_id]["effectId"].as_str().unwrap_or(""))
                    .find(|effect| effect.key == "prep_end_act_bond")
                {
                    layers += effect.number("count")?;
                }
            }
            if layers > 0 {
                for id in economy.character_bond_ids(season, carrier) {
                    if let Some(status) = bonds.get_mut(id) {
                        add_activated_bond_layer(season, id, status, layers);
                    }
                }
            }
        }
        let strategy = shop_level_effect(season, band_id, economy.shop_level)?;
        for buff in
            buffs(season, strategy).filter(|row| row.key == "prep_finish_char_bond_add_layer")
        {
            let layer = buff.number("layer")?;
            let characters = characters_by_tier(season, economy)?;
            let mut rng =
                StdRng::seed_from_u64((u64::from(self.seed as u32) << 8) | u64::from(round));
            for candidates in characters.values() {
                let unit = candidates[rng.gen_range(0..candidates.len())];
                for id in economy.character_bond_ids(season, unit) {
                    if let Some(status) = bonds.get_mut(id) {
                        add_activated_bond_layer(season, id, status, layer);
                    }
                }
            }
        }
        for (id, bond) in &economy.bonds {
            if !bond.is_active {
                continue;
            }
            let effect = bond_effect(season, band_id, id);
            for buff in buffs(season, effect).filter(|row| row.key == "bond_activated_add_layer") {
                let checked_bond = buff.text("bond")?;
                let board_count = if super::data::is_regulation_version(version_id) {
                    // 助力激活按干员去重，强化档则允许同名的初始与精锐各计一次。
                    economy.characters.values()
                        .filter(|unit| economy.is_deployed(unit.inst_id))
                        .filter(|unit| economy.character_bond_ids(season, unit).contains(checked_bond))
                        .map(|unit| unit.chess_id.as_str())
                        .collect::<BTreeSet<_>>()
                        .len() as i32
                } else {
                    economy.bonds.get(checked_bond).map_or(0, |row| row.char_cnt)
                };
                let layer = if board_count >= buff.number("count")? {
                    buff.number("more_layer")?
                } else {
                    buff.number("layer")?
                };
                for (id, status) in &mut bonds {
                    add_activated_bond_layer(season, id, status, layer);
                }
            }
        }
        let next_round_coin =
            garrison::preparation_bonds(season, economy, &mut bonds, "SERVER_PREP_FIN", self)?;
        let sale_prices = garrison::end_sale_prices(season, economy)?;
        self.finish_skill_preparation(season, band_id, round, economy)?;
        self.activate_seat_tactics(economy);
        self.directive_choice = None;
        self.credit_next_round(next_round_coin)?;
        self.carry_coin = carry;
        if super::data::is_regulation_version(version_id) {
            economy.discard_overflow_equipment();
            economy.overflow_character_rewards.clear();
            for id in self.overflow_rewards.drain(..) {
                economy.release_equipment_reward(&id);
            }
        }
        for (id, price) in sale_prices {
            if let Some(unit) = economy.characters.get_mut(&id) {
                unit.sold_price = price;
            }
        }
        economy.bonds = bonds;
        Ok(())
    }

    pub fn finish_battle(&self, season: &Value, economy: &mut Economy) -> Result<(), RuleError> {
        let mut bonds = economy.bonds.clone();
        garrison::convert_temporary_bonds(season, economy, &mut bonds)?;
        economy.bonds = bonds;
        Ok(())
    }

    pub fn record_self_battle_survivors(
        &self,
        season: &Value,
        economy: &mut Economy,
        characters: &Value,
    ) -> Result<(), RuleError> {
        let mut bonds = economy.bonds.clone();
        garrison::record_survivor_bonds(season, economy, &mut bonds, characters)?;
        economy.bonds = bonds;
        Ok(())
    }

    pub(super) fn round_refresh_garrison_progress(
        &self, season: &Value, economy: &Economy,
    ) -> Vec<Value> {
        garrison::round_refresh_progress(season, economy, self.round_refreshes)
    }

    pub fn after_shop_refresh(
        &mut self,
        season: &Value,
        band_id: &str,
        round: u8,
        economy: &mut Economy,
    ) -> Result<(), RuleError> {
        let band_id = self.directive_band(season, band_id);
        let refreshes = self.round_refreshes.saturating_add(1);
        let mut coin = economy.coin;
        for buff in
            band_buffs(season, band_id).filter(|row| row.key == "n_round_refresh_cnt_gain_coin")
        {
            let interval = buff.number("round")?;
            let count = buff.number("refresh_count")?;
            if interval > 0
                && i32::from(round) % interval == 0
                && i64::from(refreshes) == i64::from(count)
            {
                coin = add_coin(coin, buff.number("coin")?)?;
            }
        }
        let mut bonds = economy.bonds.clone();
        garrison::after_refresh(season, economy, &mut bonds, refreshes)?;
        economy.record_shop_refresh();
        economy.coin = coin;
        economy.bonds = bonds;
        self.round_refreshes = refreshes;
        Ok(())
    }

    pub(super) fn after_shop_purchase(
        &mut self,
        context: &EffectContext<'_>,
        economy: &Economy,
        purchased: &ShopGood,
    ) -> Result<(), RuleError> {
        let season = context.season;
        let band_id = self.directive_band(season, context.band_id);
        let mut purchased_coin = self.purchase_bonus_coin;
        for buff in band_buffs(season, band_id).filter(|row| row.key == "buy_bond_char_gain_coin") {
            let bond = buff.text("bond")?;
            if economy.intrinsic.has_bond(season, &purchased.chess_id, bond) {
                purchased_coin =
                    add_coin(purchased_coin, buff.number("count")?)?.min(buff.number("max_count")?);
            }
        }
        self.discount_skill_for_purchase(context, economy, purchased)?;
        self.credit_next_round(purchased_coin - self.purchase_bonus_coin)?;
        self.purchase_bonus_coin = purchased_coin;
        Ok(())
    }

    pub fn apply_bond_packet(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        source: i32,
        sequence: i16,
        changes: &[BondLayerChange],
    ) -> Result<bool, RuleError> {
        if sequence <= 0 || changes.is_empty() {
            return Err(RuleError::bad_request("卫戍协议盟约回报序号或内容无效"));
        }
        let receipt = BondReceipt {
            source,
            changes: changes.to_vec(),
        };
        if let Some(previous) = self.bond_receipts.get(&sequence) {
            return if previous == &receipt {
                Ok(false)
            } else {
                Err(RuleError::bad_request("卫戍协议盟约回报与已接收内容冲突"))
            };
        }
        let mut bonds = economy.bonds.clone();
        apply_bond_changes(season, economy, &mut bonds, source, changes)?;
        self.bond_receipts.insert(sequence, receipt);
        economy.bonds = bonds;
        Ok(true)
    }
}

pub fn active_bond_layers(economy: &Economy) -> i32 {
    economy
        .bonds
        .values()
        .filter(|bond| bond.is_active)
        .map(|bond| (bond.stack_persist_cnt + bond.stack_tmp_cnt).clamp(0, MAX_BOND_LAYERS))
        .sum()
}

pub(super) fn apply_bond_changes(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
    source: i32,
    changes: &[BondLayerChange],
) -> Result<(), RuleError> {
    if !economy.characters.contains_key(&source) {
        return Err(invalid_bond());
    }
    for change in changes {
        let (id, status) = bonds
            .iter_mut()
            .find(|(_, row)| row.bond_identifier == i32::from(change.bond_identifier))
            .ok_or_else(invalid_bond)?;
        if !status.is_active || no_stack(season, id) {
            return Err(invalid_bond());
        }
        let bucket = if change.temporary {
            &mut status.stack_tmp_cnt
        } else {
            &mut status.stack_persist_cnt
        };
        // The native client reports the changed bucket after both clamps.
        let total = (*bucket + i32::from(change.add_count)).clamp(0, MAX_BOND_LAYERS);
        if change.add_count == 0 || total == *bucket || total != i32::from(change.total_count) {
            return Err(invalid_bond());
        }
        *bucket = total;
    }
    Ok(())
}

fn invalid_bond() -> RuleError {
    RuleError::bad_request("卫戍协议盟约叠层回报无效")
}

fn no_stack(season: &Value, id: &str) -> bool {
    season["bondInfoDict"][id]["noStack"] == true
}

fn add_activated_bond_layer(season: &Value, id: &str, status: &mut BondStatus, layer: i32) {
    if status.is_active && !no_stack(season, id) {
        status.stack_persist_cnt = status
            .stack_persist_cnt
            .saturating_add(layer)
            .clamp(0, MAX_BOND_LAYERS);
    }
}

fn characters_by_tier<'a>(
    season: &Value,
    economy: &'a Economy,
) -> Result<BTreeMap<i64, Vec<&'a Character>>, RuleError> {
    let mut by_tier = BTreeMap::<i64, Vec<&Character>>::new();
    for unit in economy.characters.values() {
        if !economy.is_deployed(unit.inst_id) {
            continue;
        }
        let normal_id = season["chessNormalIdLookupDict"][&unit.chess_id]
            .as_str()
            .unwrap_or(&unit.chess_id);
        let tier = season["charShopChessDatas"][normal_id]["chessLevel"]
            .as_i64()
            .ok_or_else(|| RuleError::internal("缺少卫戍协议调度干员等阶"))?;
        by_tier.entry(tier).or_default().push(unit);
    }
    Ok(by_tier)
}

fn shop_level_effect<'a>(
    season: &'a Value,
    band_id: &str,
    level: i32,
) -> Result<&'a str, RuleError> {
    let mut effect = band_effect(season, band_id);
    let mut seen = BTreeSet::new();
    while seen.insert(effect) {
        let skill = &season["skillInfoDataDict"][effect];
        if skill["unlockType"] != "band_skill_load_by_shop_lv" {
            return Ok(effect);
        }
        let required = skill["unlockParam"]
            .as_array()
            .and_then(|values| values.first())
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<i32>().ok())
            .ok_or_else(|| RuleError::internal("无效的卫戍协议策略升级等级"))?;
        if level < required {
            return Ok(effect);
        }
        effect = skill["unlockEffectId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal("未配置卫戍协议策略升级效果"))?;
    }
    Err(RuleError::internal("卫戍协议策略升级循环"))
}

fn bond_effect<'a>(season: &'a Value, band_id: &str, bond_id: &str) -> &'a str {
    let original = season["bondInfoDict"][bond_id]["effectId"]
        .as_str()
        .unwrap_or("");
    band_buffs(season, band_id)
        .filter(|row| row.key == "auto_chess_effect_replace")
        .find_map(|row| row.parameter(original)?.get("valueStr")?.as_str())
        .unwrap_or(original)
}

pub(super) fn harmony_bonus(season: &Value) -> Result<i32, RuleError> {
    let effect = season["bondInfoDict"]["maniShip"]["effectId"].as_str().unwrap_or("");
    buffs(season, effect)
        .find(|buff| buff.key == "other_bond_add_trigger_cnt")
        .ok_or_else(|| RuleError::internal("缺少卫戍协议调和人数加成"))?
        .number("count")
}

#[derive(Default)]
pub(super) struct MiracleRefresh {
    pub same_tier: bool,
    pub free_basis_points: usize,
}

pub(super) fn miracle_refresh(season: &Value, economy: &Economy) -> Result<MiracleRefresh, RuleError> {
    let mut refresh = MiracleRefresh::default();
    let id = "miraShip";
    let Some(bond) = economy.bonds.get(id).filter(|bond| bond.is_active) else {
        return Ok(refresh);
    };
    let layers = bond.stack_persist_cnt.saturating_add(bond.stack_tmp_cnt).clamp(0, MAX_BOND_LAYERS);
    let peak = economy.bond_peaks.get(id).copied().unwrap_or(0).max(i64::from(layers));
    let Some(effect) = season["bondInfoDict"][id]["effectId"].as_str() else {
        return Ok(refresh);
    };
    for buff in buffs(season, effect) {
        match buff.key {
            "bond_refresh_shop_next_free" => {
                let probability = |key| buff.parameter(key)
                    .and_then(|row| row["value"].as_f64())
                    .filter(|value| (0.0..=1.0).contains(value))
                    .ok_or_else(|| buff.invalid_parameter(key));
                let chance = probability("baseprob")? + f64::from(layers) * probability("prob")?;
                refresh.free_basis_points = (chance.min(1.0) * 10_000.0).round() as usize;
            }
            "bond_layer_shop_same_tier" => refresh.same_tier = peak >= i64::from(buff.number("layer")?),
            _ => {}
        }
    }
    Ok(refresh)
}

pub(super) fn is_round_projection(season: &Value, chess_id: &str) -> bool {
    let Some(effect) = season["trapChessDataDict"][chess_id]["effectId"].as_str() else {
        return false;
    };
    buffs(season, effect).any(|row| row.key == "equip_round_start_upgrade_char")
}

fn band_effect<'a>(season: &'a Value, band_id: &str) -> &'a str {
    season["bandDataListDict"][band_id]["effectId"]
        .as_str()
        .unwrap_or("")
}

pub(super) fn round_promotion_bonus(
    season: &Value,
    band_id: &str,
) -> Result<Option<(u8, u8)>, RuleError> {
    let Some(effect) = band_buffs(season, band_id)
        .find(|effect| effect.key == "promote_char_extra_award")
    else {
        return Ok(None);
    };
    let positive = |key| {
        u8::try_from(effect.number(key)?).ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| effect.invalid_parameter(key))
    };
    Ok(Some((positive("n")?, positive("count")?)))
}

pub(super) fn round_equipment_bonus(
    season: &Value,
    band_id: &str,
) -> Result<Option<(u8, u8)>, RuleError> {
    let Some(buff) =
        band_buffs(season, band_id).find(|buff| buff.key == "promote_equip_extra_award")
    else {
        return Ok(None);
    };
    if buff.number("select_count")? != 1 {
        return Err(buff.invalid_parameter("select_count"));
    }
    let positive = |key| {
        u8::try_from(buff.number(key)?)
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| buff.invalid_parameter(key))
    };
    Ok(Some((positive("n")?, positive("count")?)))
}

#[derive(Clone, Copy)]
pub(super) struct MysteryCustomer<'a> {
    pub effect_id: &'a str,
    buff: Buff<'a>,
}

pub(super) fn mystery_customer<'a, 'b>(
    season: &'a Value,
    mut bands: impl Iterator<Item = &'b str>,
) -> Option<MysteryCustomer<'a>> {
    bands.find_map(|band| {
        let effect_id = band_effect(season, band);
        let buff = buffs(season, effect_id)
            .find(|buff| buff.key == "round_start_all_player_change_enemy_2")?;
        Some(MysteryCustomer { effect_id, buff })
    })
}

impl<'a> MysteryCustomer<'a> {
    pub(super) fn replacements<'b>(
        self,
        round: u8,
        seed: i32,
        waves: impl DoubleEndedIterator<Item = (usize, &'b str)> + Clone,
    ) -> Result<(Vec<(usize, &'a str)>, u8), RuleError> {
        let buff = self.buff;
        if i32::from(round) < buff.number("round")? {
            return Ok((Vec::new(), 0));
        }
        let coin = u8::try_from(buff.number("count")?).map_err(|_| buff.invalid_parameter("count"))?;
        let pool: Vec<_> = buff.text("enemylist")?.split(',').filter(|id| !id.is_empty()).collect();
        if pool.is_empty() {
            return Err(buff.invalid_parameter("enemylist"));
        }
        // 303 模板已有目标时只绑定原组，不能再追加另一轮替换。
        let existing: Vec<_> = waves.clone().filter_map(|(index, key)| {
            pool.iter().copied().find(|&id| id == key).map(|id| (index, id))
        }).collect();
        if !existing.is_empty() {
            return Ok((existing, coin));
        }
        let weight = |key| {
            buff.parameter(key).and_then(|row| row["value"].as_f64())
                .filter(|value| (0.0..=1.0).contains(value))
                .ok_or_else(|| buff.invalid_parameter(key))
        };
        let lower = weight("minweight")?;
        let upper = weight("maxweight")?;
        // 规程黑板的 min=0 可能省略 value。两档权重按本服累计阈值解释。
        let min = buff.parameter("min").ok_or_else(|| buff.invalid_parameter("min"))?;
        if min["value"].as_f64().unwrap_or(0.0) != 0.0 || buff.number("max")? != 2 {
            return Err(buff.invalid_parameter("max"));
        }
        if lower > upper {
            return Err(buff.invalid_parameter("minweight"));
        }
        let mut rng = StdRng::seed_from_u64((u64::from(seed as u32) << 8) ^ u64::from(round) ^ 0x6475_636b);
        let roll = rng.gen::<f64>();
        if roll < lower {
            return Ok((Vec::new(), 0));
        }
        let enemy = pool[rng.gen_range(0..pool.len())];
        let groups = 1 + usize::from(roll >= upper);
        let mut selected: Vec<_> = waves.rev().take(groups).map(|(index, _)| (index, enemy)).collect();
        selected.reverse();
        Ok((selected, coin))
    }
}

fn band_buffs<'a>(season: &'a Value, band_id: &str) -> impl Iterator<Item = Buff<'a>> {
    buffs(season, band_effect(season, band_id))
}

fn buffs<'a>(season: &'a Value, effect_id: &str) -> impl Iterator<Item = Buff<'a>> {
    season["effectBuffInfoDataDict"][effect_id]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some(Buff {
                key: row["key"].as_str()?,
                parameters: &row["blackboard"],
            })
        })
}

#[derive(Clone, Copy)]
struct Buff<'a> {
    key: &'a str,
    parameters: &'a Value,
}

impl<'a> Buff<'a> {
    fn parameter(&self, key: &str) -> Option<&'a Value> {
        self.parameters
            .as_array()?
            .iter()
            .find(|row| row["key"].as_str() == Some(key))
    }

    fn number(&self, key: &str) -> Result<i32, RuleError> {
        self.parameter(key)
            .and_then(|row| row["value"].as_f64())
            .filter(|value| {
                *value >= f64::from(i32::MIN)
                    && *value <= f64::from(i32::MAX)
                    && value.fract() == 0.0
            })
            .map(|value| value as i32)
            .ok_or_else(|| self.invalid_parameter(key))
    }

    fn text(&self, key: &str) -> Result<&'a str, RuleError> {
        self.parameter(key)
            .and_then(|row| row["valueStr"].as_str())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| self.invalid_parameter(key))
    }

    fn invalid_parameter(&self, key: &str) -> RuleError {
        RuleError::internal(format!(
            "invalid AutoChess effect parameter {}/{}",
            self.key, key
        ))
    }
}

pub(super) fn add_coin(coin: i32, adjustment: i32) -> Result<i32, RuleError> {
    coin.checked_add(adjustment)
        .filter(|value| *value >= 0)
        .map(|value| value.min(MAX_COIN))
        .ok_or_else(|| RuleError::internal("无效的卫戍协议资金效果"))
}

#[cfg(test)]
#[test]
#[ignore = "requires the installed regulation package"]
fn stronghold_refresh_garrison_uses_real_round_count() {
    use serde_json::json;
    let package = dtnext_data::Package::open(
        std::env::var_os("DTNEXT_ASSIST_TEST_PACKAGE").unwrap()
    ).unwrap();
    let data = AutoChessData::load(&package).unwrap();
    let season = data.season("act3autochess", "V3_1_1").unwrap();
    let mut economy = Economy::new(1, false);
    for (id, chess_id) in [(101, "chess_char_4_25_a"), (102, "chess_char_4_25_b"), (103, "chess_char_1_03_a")] {
        economy.characters.insert(id, Character {
            inst_id: id, chess_id: chess_id.to_owned(), chess_identifier: 0,
            equip_inst_ids: Vec::new(), sold_price: 0,
        });
    }
    let mut effects = EffectState::default();
    let expected = |count| vec![
        json!({"instanceId":101,"tag":"single","count":count}),
        json!({"instanceId":102,"tag":"single","count":count}),
    ];
    assert_eq!(effects.round_refresh_garrison_progress(season, &economy), expected(0));
    // Automatic restocks only change the store sequence, not this counter.
    economy.refresh_seq = 97;
    assert_eq!(effects.round_refresh_garrison_progress(season, &economy), expected(0));
    effects.after_shop_refresh(season, "band_weakness", 1, &mut economy).unwrap();
    effects.after_shop_refresh(season, "band_weakness", 1, &mut economy).unwrap();
    assert_eq!(effects.round_refresh_garrison_progress(season, &economy), expected(2));
    effects.begin_round(season, "band_weakness", 2, 0).unwrap();
    assert_eq!(effects.round_refresh_garrison_progress(season, &economy), expected(0));
}
