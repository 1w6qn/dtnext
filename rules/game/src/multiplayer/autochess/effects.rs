use super::economy::{normal_id, BondStatus, Character, Economy, ShopGood};
use super::special_preparation::BattleTactic;
use dtnext_rules_core::prelude::*;
use rand::{rngs::StdRng, Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod bonds;
mod bonuses;
mod garrison;
mod preparation;
mod shop;
mod skill;

pub use bonds::active_bond_layers;
pub(super) use bonds::apply_bond_changes;
use bonds::{add_activated_bond_layer, no_stack};
pub(super) use bonuses::{
    harmony_bonus, is_round_projection, miracle_refresh, mystery_customer, round_equipment_bonus,
    round_promotion_bonus, MysteryCustomer,
};
pub(crate) use shop::EffectContext;

const MAX_BOND_LAYERS: i32 = 999;
const MAX_COIN: i32 = u8::MAX as i32;
const FIXED_ROUND_REWARD: &str = "preparation_start_gain_chess_from_round";

pub(super) fn fixed_strategy_characters<'a>(
    season: &'a Value,
    band_id: &str,
) -> impl Iterator<Item = RuleResult<&'a str>> {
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
    season["trapChessDataDict"][chess_id]["effectId"]
        .as_str()
        .is_some_and(|effect| buffs(season, effect).any(|row| row.key == COIN_JAR_EFFECT))
}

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
    directive_progress: BTreeMap<String, skill::DirectiveProgress>,
    selected_directive: Option<String>,
    directive_choice: Option<skill::DirectiveChoice>,
    round_directive_uses: BTreeMap<String, u8>,
    previous_coin_cost: i32,
    skill_bond_max_add: BTreeMap<i32, i16>,
    extra_preparation_end: Option<(i32, u8)>,
    battle_skill_effects: Vec<skill::BattleSkillEffect>,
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
    pub fn new(seed: i32) -> Self {
        Self {
            seed,
            ..Self::default()
        }
    }

    // 骰子保留原策略的身份和周期选择，技能与被动效果跟随当前指令。
    pub(super) fn directive_band<'a>(&self, season: &'a Value, strategy: &'a str) -> &'a str {
        self.selected_directive
            .as_deref()
            .and_then(|id| season["skillInfoDataDict"][id]["bandId"].as_str())
            .filter(|id| !id.is_empty())
            .unwrap_or(strategy)
    }

    pub(super) fn reset_battle_bond_receipts(&mut self) {
        self.bond_receipts.clear();
    }

    pub(super) fn global_battle_effects(&self) -> Vec<&str> {
        self.battle_tactics
            .iter()
            .filter_map(|(id, tactic)| {
                matches!(tactic, BattleTactic::Global).then_some(id.as_str())
            })
            .collect()
    }

    pub fn begin_round(
        &mut self,
        season: &Value,
        band_id: &str,
        round: u8,
        mut base_income: i32,
    ) -> RuleResult<i32> {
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
        self.reset_round();
        Ok(income)
    }

    fn reset_round(&mut self) {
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
    }

    pub fn credit_next_round(&mut self, coin: i32) -> RuleResult {
        RuleError::internal_if(coin < 0, "卫戍协议下回合资金奖励无效")?;
        self.next_coin = self.next_coin.saturating_add(coin).min(MAX_COIN);
        Ok(())
    }

    pub(super) fn carried_funds(&self) -> i32 {
        self.carry_coin
    }

    pub fn finish_battle(&self, season: &Value, economy: &mut Economy) -> RuleResult {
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
    ) -> RuleResult {
        let mut bonds = economy.bonds.clone();
        garrison::record_survivor_bonds(season, economy, &mut bonds, characters)?;
        economy.bonds = bonds;
        Ok(())
    }

    pub(super) fn round_refresh_garrison_progress(
        &self,
        season: &Value,
        economy: &Economy,
    ) -> Vec<Value> {
        garrison::round_refresh_progress(season, economy, self.round_refreshes)
    }

    pub fn after_shop_refresh(
        &mut self,
        season: &Value,
        band_id: &str,
        round: u8,
        economy: &mut Economy,
    ) -> RuleResult {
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
    ) -> RuleResult {
        let season = context.season;
        let band_id = self.directive_band(season, context.band_id);
        let mut purchased_coin = self.purchase_bonus_coin;
        for buff in band_buffs(season, band_id).filter(|row| row.key == "buy_bond_char_gain_coin") {
            let bond = buff.text("bond")?;
            if economy
                .intrinsic
                .has_bond(season, &purchased.chess_id, bond)
            {
                purchased_coin =
                    add_coin(purchased_coin, buff.number("count")?)?.min(buff.number("max_count")?);
            }
        }
        self.discount_skill_for_purchase(context, economy, purchased)?;
        self.credit_next_round(purchased_coin - self.purchase_bonus_coin)?;
        self.purchase_bonus_coin = purchased_coin;
        Ok(())
    }
}

fn unlocked_effect(skill: &Value) -> Option<&str> {
    skill["unlockEffectId"].as_str().filter(|id| !id.is_empty())
}

fn advance_skill<'a>(
    season: &'a Value,
    effect: &mut &'a str,
    shop_level: i32,
    other_progress: impl Fn(&str, &Value) -> Option<(i32, usize)>,
) -> Result<(i32, i32), &'static str> {
    let mut seen = BTreeSet::new();
    while seen.insert(*effect) {
        let skill = &season["skillInfoDataDict"][*effect];
        let args = &skill["unlockParam"];
        let condition = match skill["unlockType"].as_str() {
            Some("band_skill_load_by_shop_lv") => Some((shop_level, 0)),
            Some(kind) => other_progress(kind, args),
            None => None,
        };
        let Some((progress, index)) = condition else { return Ok((0, 0)) };
        let target = args[index].as_str().and_then(|value| value.parse::<i32>().ok())
            .ok_or("无效的卫戍协议策略升级等级")?;
        let next = unlocked_effect(skill);
        if progress < target {
            return Ok(if next.is_some() { (progress, target) } else { (0, 0) });
        }
        *effect = next.ok_or("未配置卫戍协议策略升级效果")?;
    }
    Err("卫戍协议策略升级循环")
}

fn shop_level_effect<'a>(season: &'a Value, band_id: &str, level: i32) -> RuleResult<&'a str> {
    let mut effect = band_effect(season, band_id);
    advance_skill(season, &mut effect, level, |_, _| None).map_err(RuleError::internal)?;
    Ok(effect)
}

fn bond_effect<'a>(season: &'a Value, band_id: &str, bond_id: &str) -> &'a str {
    let original = season["bondInfoDict"][bond_id]["effectId"].str_or_empty();
    band_buffs(season, band_id)
        .filter(|row| row.key == "auto_chess_effect_replace")
        .find_map(|row| row.parameter(original)?.get("valueStr")?.as_str())
        .unwrap_or(original)
}

fn band_effect<'a>(season: &'a Value, band_id: &str) -> &'a str {
    season["bandDataListDict"][band_id]["effectId"].str_or_empty()
}

fn band_buffs<'a>(season: &'a Value, band_id: &str) -> impl Iterator<Item = Buff<'a>> {
    buffs(season, band_effect(season, band_id))
}

fn buffs<'a>(season: &'a Value, effect_id: &str) -> impl Iterator<Item = Buff<'a>> {
    season["effectBuffInfoDataDict"][effect_id]
        .array_items()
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

    fn number(&self, key: &str) -> RuleResult<i32> {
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

    fn probability(&self, key: &str) -> RuleResult<f64> {
        self.parameter(key)
            .and_then(|row| row["value"].as_f64())
            .filter(|value| (0.0..=1.0).contains(value))
            .ok_or_else(|| self.invalid_parameter(key))
    }

    fn positive(&self, key: &str) -> RuleResult<i32> {
        let number = self.number(key)?;
        (number > 0)
            .then_some(number)
            .ok_or_else(|| self.invalid_parameter(key))
    }

    fn positive_byte(&self, key: &str) -> RuleResult<u8> {
        u8::try_from(self.positive(key)?).map_err(|_| self.invalid_parameter(key))
    }

    fn text(&self, key: &str) -> RuleResult<&'a str> {
        self.parameter(key)
            .and_then(|row| row["valueStr"].as_str())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| self.invalid_parameter(key))
    }

    fn matching_numbers(&self, key: &str, matches: impl Fn(i32) -> bool) -> RuleResult<i32> {
        self.text(key)?.split(',').try_fold(0, |count, text| {
            let number = text.parse().map_err(|_| self.invalid_parameter(key))?;
            Ok(count + i32::from(matches(number)))
        })
    }

    fn invalid_parameter(&self, key: &str) -> RuleError {
        RuleError::internal(format!(
            "invalid AutoChess effect parameter {}/{}",
            self.key, key
        ))
    }
}

pub(super) fn add_coin(coin: i32, adjustment: i32) -> RuleResult<i32> {
    coin.checked_add(adjustment)
        .filter(|value| *value >= 0)
        .map(|value| value.min(MAX_COIN))
        .or_internal("无效的卫戍协议资金效果")
}
