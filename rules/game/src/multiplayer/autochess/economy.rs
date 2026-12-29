mod board;
mod bonds;
mod catalog;
mod characters;
mod editor;
mod equipment;
mod lineup;
mod offers;
mod restock;
mod stock;

use super::{
    effects::{
        is_coin_jar, is_round_projection, miracle_refresh, round_equipment_bonus,
        round_promotion_bonus, EffectContext,
    },
    equipment_stock::EquipmentStock,
    AutoChessData,
};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use board::solo_boss_cells;
use catalog::{equipment_candidates, offer, Shop};
use stock::CharacterStock;

const CHARACTER_RESERVE_FULL: &str = "卫戍协议干员整备区已满";
const EQUIPMENT_RESERVE_FULL: &str = "卫戍协议装备整备区已满";
const CHAR: u8 = 0;
const EQUIP: u8 = 1;
const TOKEN: u8 = 3;
const SOLO_BOSS_FIRST_ROW: i32 = 17;
pub(super) const SOLO_BOSS_MOVE_OFFSET: i32 = (SOLO_BOSS_FIRST_ROW - 2) << 16;

// 两版都优先消耗已部署的同名棋子，第一份材料决定晋升后的保留位置或实例。
pub(in crate::multiplayer) fn promotion_materials<I: Copy + Ord>(
    count: usize,
    copies: impl Iterator<Item = I>,
    deployed: impl Fn(I) -> bool,
) -> Option<Vec<I>> {
    if count == 0 {
        return None;
    }
    let mut ids: Vec<_> = copies.collect();
    if ids.len() < count {
        return None;
    }
    ids.sort_by_key(|&id| (!deployed(id), id));
    ids.truncate(count);
    Some(ids)
}

pub(super) enum RecruitSource {
    Reward,
    Refresh,
    Exchange,
}

struct AcquiredCharacter {
    inst_id: i32,
    merge: Option<CharacterMerge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopGood {
    pub slot_id: i32,
    pub chess_id: String,
    pub chess_identifier: i32,
    pub chess_type: u8,
    pub price: i32,
    pub is_frozen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Character {
    pub inst_id: i32,
    pub chess_id: String,
    // 精锐棋子使用原编队位。保留映射以便换包后仍可读取上阵干员。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) squad_id: Option<String>,
    pub chess_identifier: i32,
    pub equip_inst_ids: Vec<i32>,
    pub sold_price: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Equipment {
    pub inst_id: i32,
    pub chess_id: String,
    pub chess_identifier: i32,
    // Old saves did not track the passbook; accrue only rounds observed after loading.
    #[serde(default)]
    pub(super) coin_jar_rounds: u8,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub inst_id: i32,
    pub position: i32,
    pub direction: u8,
    pub chess_type: u8,
}

#[derive(Debug, Clone)]
pub(crate) struct CharacterMerge {
    pub(crate) chess_identifier: i32,
    pub(crate) positions: Vec<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BondStatus {
    pub bond_identifier: i32,
    pub stack_persist_cnt: i32,
    pub stack_tmp_cnt: i32,
    pub char_cnt: i32,
    pub is_active: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoardCells {
    pub battlefield: BTreeSet<i32>,
    pub character_bench: BTreeSet<i32>,
    pub equipment_bench: BTreeSet<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BondRefresh {
    bond_id: String,
    minimum: u8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TitleCounters {
    pub funds_spent: u64,
    pub character_promotions: u64,
    pub equipment_uses: u64,
    #[serde(default)]
    pub equipment_obtained: u64,
    #[serde(default)]
    pub characters_sold: u64,
    #[serde(default)]
    pub shop_refreshes: u64,
    #[serde(default)]
    pub shop_upgrades: u64,
    #[serde(default)]
    pub recruits_by_bond: BTreeMap<String, u64>,
}

/// 商品和指令按干员自身盟约匹配，装备赋予的盟约只属于佩戴实例。
#[derive(Debug, Clone, Default)]
pub(super) struct IntrinsicBonds {
    solo_diy: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Economy {
    #[serde(skip)]
    character_merges: Vec<CharacterMerge>,
    #[serde(skip)]
    other_character_copies: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub(super) overflow_character_rewards: VecDeque<String>,
    #[serde(skip)]
    equipment_stock_base: Option<EquipmentStock>,
    #[serde(skip)]
    pub(super) intrinsic: IntrinsicBonds,
    #[serde(default)]
    opening_bans: BTreeSet<String>,
    pub coin: i32,
    pub shop_level: i32,
    pub upgrade_price: i32,
    pub refresh_price: i32,
    #[serde(default)]
    pub free_refresh_cnt: i32,
    #[serde(default)]
    pub(super) pending_character_upgrades: i32,
    #[serde(default)]
    pub(super) pending_equipment_upgrades: i32,
    pub refresh_seq: i32,
    #[serde(default)]
    bond_refreshes: VecDeque<BondRefresh>,
    pub goods: BTreeMap<i32, ShopGood>,
    pub special_goods: BTreeMap<i32, ShopGood>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pending_promotion_shops: VecDeque<BTreeMap<i32, ShopGood>>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pending_special_choices: VecDeque<u8>,
    #[serde(default)]
    special_choices_remaining: u8,
    #[serde(default)]
    deployment_limit: u8,
    #[serde(skip)]
    equipment_bonds_dirty: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    promotion_bonus: Option<RoundPromotionBonus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    equipment_promotion_bonus: Option<RoundPromotionBonus>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    preferential_refreshes: VecDeque<String>,
    pub characters: BTreeMap<i32, Character>,
    pub equipment: BTreeMap<i32, Equipment>,
    pub positions: BTreeMap<i32, Position>,
    // Field tokens can share an instance ID with their host and with each other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    token_positions: Vec<Position>,
    #[serde(default)]
    pub bonds: BTreeMap<String, BondStatus>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) bond_peaks: BTreeMap<String, i64>,
    pub board_cells: BoardCells,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title_counters: Option<TitleCounters>,
    rng: u64,
    next_inst_id: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoundPromotionBonus {
    before_award: u8,
    extra_choices: u8,
}

impl RoundPromotionBonus {
    fn advance(&mut self) -> Option<u8> {
        self.before_award = self.before_award.checked_sub(1)?;
        (self.before_award == 0).then_some(self.extra_choices)
    }
}

impl Economy {
    pub fn new(seed: u64, track_titles: bool) -> Self {
        Self {
            shop_level: 1,
            title_counters: track_titles.then(TitleCounters::default),
            rng: seed,
            next_inst_id: 1,
            ..Self::default()
        }
    }

    pub(super) fn take_character_merges(&mut self) -> Vec<CharacterMerge> {
        std::mem::take(&mut self.character_merges)
    }

    pub(super) fn set_opening_bans(&mut self, banned: BTreeSet<String>) {
        self.opening_bans = banned;
    }

    pub(super) fn set_solo_diy_bonds(&mut self, bonds: BTreeMap<String, String>) {
        self.intrinsic.solo_diy = bonds;
    }

    pub(super) fn title_counters(&self) -> Option<&TitleCounters> {
        self.title_counters.as_ref()
    }

    pub(super) fn record_shop_refresh(&mut self) {
        if let Some(counters) = &mut self.title_counters {
            counters.shop_refreshes = counters.shop_refreshes.saturating_add(1);
        }
    }

    pub(super) fn reset_promotion_bonuses(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        band_id: &str,
    ) -> RuleResult {
        let bonus = |(before_award, extra_choices)| RoundPromotionBonus {
            before_award,
            extra_choices,
        };
        self.promotion_bonus = if data.is_legacy() {
            None
        } else {
            round_promotion_bonus(season, band_id)?.map(bonus)
        };
        self.equipment_promotion_bonus = round_equipment_bonus(season, band_id)?.map(bonus);
        Ok(())
    }

    pub(super) fn promotion_progress(&self, limit: u8) -> Option<[i32; 2]> {
        let remaining = self.promotion_bonus.as_ref()?.before_award;
        let used = limit.checked_sub(remaining)?;
        Some([i32::from(used), i32::from(limit)])
    }

    pub fn begin_round(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        band_id: &str,
        mode_id: &str,
        squad: &Value,
        round: u8,
        round_income: i32,
    ) -> RuleResult {
        let round_key = round.to_string();
        if round_income < 0 || data.shared["turnInfoDataDict"][mode_id][&round_key].is_null() {
            return Err(RuleError::internal("无效的卫戍协议回合资金配置"));
        }
        let mut next = self.clone();
        let shop = Shop::new(data, season, mode_id, squad)?;
        next.coin = round_income;
        next.reset_promotion_bonuses(data, season, band_id)?;
        if !data.is_legacy() {
            for item in next.equipment.values_mut() {
                if is_coin_jar(season, &item.chess_id) {
                    item.coin_jar_rounds = item.coin_jar_rounds.saturating_add(1);
                }
            }
        }
        next.record_bond_peaks();
        for bond in next.bonds.values_mut() {
            bond.stack_tmp_cnt = 0;
        }
        next.refresh_price = number(&season["constData"], "shopRefreshPrice")?;
        next.upgrade_price = if round == 1 {
            number(shop.level(next.shop_level)?, "initialUpgradePrice")?
        } else {
            (next.upgrade_price - 1).max(0)
        };
        next.restock(&shop, false, &[])?;
        if !data.is_legacy() {
            // 冻结商品只跨一次回合，新休整期按普通商品处理。
            for good in next.goods.values_mut() {
                good.is_frozen = false;
            }
            next.resolve_round_projections(&shop)?;
        }
        next.finish_acquisition(&shop)?;
        *self = next;
        Ok(())
    }

    pub fn end_preparation(&mut self) {
        self.coin = 0;
        self.goods.retain(|_, good| good.is_frozen);
        self.special_goods.clear();
        self.pending_promotion_shops.clear();
        self.pending_special_choices.clear();
        self.special_choices_remaining = 0;
    }

    pub(super) fn apply_to_candidate(
        &mut self,
        context: &EffectContext<'_>,
        action: &str,
        args: &Value,
    ) -> RuleResult<Option<CharacterMerge>> {
        let shop = Shop::for_effect(context)?;
        let legacy = context.data.is_legacy();
        let mut merge = None;
        match action {
            "shopRefresh" => self.refresh_shop(&shop)?,
            "shopBuy" => {
                let slot = argument(args, "slotId")?;
                let special = flag(args, "isSpecial")?;
                merge = self.buy(&shop, slot, special)?;
            }
            "shopFrozen" => {
                self.check_regular_shop()?;
                let frozen = flag(args, "isFrozen")?;
                self.goods
                    .values_mut()
                    .for_each(|good| good.is_frozen = frozen);
            }

            "shopUpgrade" => self.upgrade_shop(&shop)?,
            "useEquip" => self.use_equip(context.data, context.season, args)?,
            "destroyChess" => {
                self.destroy(argument(args, "instId")?, argument(args, "chessType")?)?
            }
            "changePosition" => {
                // nativeLocalLayout 由原生传输层根据当前连接标记。
                let native_local_layout = !legacy
                    && context.mode_id.starts_with("mode_single_")
                    && args["nativeLocalLayout"] == true;
                self.change_positions(&shop, args, native_local_layout)?;
            }
            _ => return Err(RuleError::bad_request("卫戍协议经营操作不可用")),
        }
        if action == "changePosition" && !legacy {
            self.fill_missing_bench();
        } else {
            self.fill_bench();
        }
        self.refresh_bonds(shop.data, shop.season, shop.mode)?;
        Ok(merge)
    }

    pub(super) fn grant_coin(&mut self, count: i32) -> RuleResult {
        self.coin = super::effects::add_coin(self.coin, count)?;
        Ok(())
    }

    fn check_regular_shop(&self) -> RuleResult {
        RuleError::reject_if(!self.special_goods.is_empty(), "请先完成临时调度")
    }

    pub(super) fn spend(&mut self, price: i32) -> RuleResult {
        self.coin = self
            .coin
            .checked_sub(price)
            .filter(|coin| *coin >= 0)
            .or_bad_request("卫戍协议资金不足")?;
        if let Some(counters) = &mut self.title_counters {
            counters.funds_spent = counters
                .funds_spent
                .saturating_add(u64::try_from(price).unwrap_or_default());
        }
        Ok(())
    }

    fn allocate_id(&mut self) -> RuleResult<i32> {
        let id = self.next_inst_id;
        self.next_inst_id = id.checked_add(1).or_internal("卫戍协议棋子实例号已用尽")?;
        Ok(id)
    }

    pub(super) fn sample(&mut self, count: usize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let value = crate::random::next_u64(&mut self.rng);
        Some(((u128::from(value) * count as u128) >> 64) as usize)
    }

    fn destroy(&mut self, inst_id: i32, chess_type: i32) -> RuleResult {
        match chess_type {
            0 => {
                let unit = self
                    .characters
                    .remove(&inst_id)
                    .or_bad_request("卫戍协议干员实例不存在")?;
                self.positions.remove(&inst_id);
                self.grant_coin(unit.sold_price)?;
                if let Some(counters) = &mut self.title_counters {
                    counters.characters_sold = counters.characters_sold.saturating_add(1);
                }
            }
            1 if self.equipment.contains_key(&inst_id) => {
                RuleError::reject_if(
                    !self.equipment_on_bench(inst_id),
                    "只能销毁整备区内的卫戍协议装备",
                )?;
                self.remove_equipment(inst_id);
            }
            _ => return Err(RuleError::bad_request("卫戍协议棋子实例不存在")),
        }
        Ok(())
    }
}

pub(super) fn sample_special_offers(
    mut pool: Vec<ShopGood>,
    count: u8,
    mut sample: impl FnMut(&[ShopGood]) -> Option<usize>,
) -> BTreeMap<i32, ShopGood> {
    let mut offers = BTreeMap::new();
    for slot in 0..i32::from(count) {
        if pool.is_empty() {
            break;
        }
        let Some(index) = sample(&pool) else { break };
        let mut good = pool.swap_remove(index);
        good.slot_id = slot;
        good.price = 0;
        offers.insert(slot, good);
    }
    offers
}

pub(super) fn normal_id<'a>(season: &'a Value, id: &'a str) -> &'a str {
    season["chessNormalIdLookupDict"][id].as_str().unwrap_or(id)
}

fn promoted_slot(season: &Value, id: &str) -> Option<String> {
    let normal = normal_id(season, id);
    (normal != id).then(|| normal.to_owned())
}

pub(super) fn price_by_tier<'a>(season: &'a Value, id: &str, tier: i32) -> RuleResult<&'a Value> {
    let golden = season["charChessDataDict"][id]["isGolden"].as_bool();
    season["shopCharChessInfoData"][tier.to_string()]
        .array_items()
        .find(|entry| entry["isGolden"].as_bool() == golden)
        .or_internal("缺少卫戍协议干员商品价格")
}

fn object(value: &Value) -> RuleResult<&Map<String, Value>> {
    value.as_object().or_internal("缺少卫戍协议商店或棋池目录")
}

fn merge_material_count(row: &Value) -> RuleResult<usize> {
    if text_opt(row, "upgradeChessId").is_none() {
        return Ok(0);
    }
    Ok((number(row, "upgradeNum")? - 1).max(0) as usize)
}

fn number(row: &Value, field: &str) -> RuleResult<i32> {
    row[field]
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .filter(|n| *n >= 0)
        .ok_or_else(|| RuleError::internal(format!("无效的卫戍协议配置字段 {field}")))
}

fn limit(season: &Value, field: &str) -> RuleResult<usize> {
    number(&season["constData"], field).map(|n| n as usize)
}

fn text_opt<'a>(row: &'a Value, field: &str) -> Option<&'a str> {
    row[field].as_str().filter(|value| !value.is_empty())
}

fn argument(args: &Value, field: &str) -> RuleResult<i32> {
    args[field]
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| RuleError::bad_request(format!("无效的卫戍协议操作字段 {field}")))
}

fn flag(args: &Value, field: &str) -> RuleResult<bool> {
    args[field]
        .as_bool()
        .ok_or_else(|| RuleError::bad_request(format!("无效的卫戍协议操作字段 {field}")))
}
