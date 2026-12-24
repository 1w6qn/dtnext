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

mod editor_equips;
mod editor_shop;
mod editor_units;

const CHARACTER_RESERVE_FULL: &str = "卫戍协议干员整备区已满";
const EQUIPMENT_RESERVE_FULL: &str = "卫戍协议装备整备区已满";
const CHAR: u8 = 0;
const EQUIP: u8 = 1;
const TOKEN: u8 = 3;
const SOLO_BOSS_FIRST_ROW: i32 = 17;
pub(super) const SOLO_BOSS_MOVE_OFFSET: i32 = (SOLO_BOSS_FIRST_ROW - 2) << 16;

// 规程内容表只给阶次。各阶单人份数采用 2026-11-24 黑蓑影卫攻略组的刷新统计。
const CHARACTER_COPIES: [usize; 6] = [12, 14, 18, 16, 8, 5];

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

struct CharacterStock<'a> {
    season: &'a Value,
    used: BTreeMap<String, usize>,
    multi: bool,
    legacy: bool,
}

impl CharacterStock<'_> {
    fn remaining(&self, id: &str) -> usize {
        if self.legacy {
            return 1;
        }
        let tier = self.season["charShopChessDatas"][id]["chessLevel"].as_u64();
        let Some(&base) = tier
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| CHARACTER_COPIES.get(i as usize))
        else {
            return 0;
        };
        let shared = self.multi && self.season["diyChessDict"][id].is_null();
        let limit = if shared { base * 2 } else { base };
        limit.saturating_sub(self.used.get(id).copied().unwrap_or(0))
    }

    fn display(&mut self, id: &str) {
        *self.used.entry(id.to_owned()).or_default() += 1;
    }

    fn draw<'a>(&self, economy: &mut Economy, pool: &'a [ShopGood]) -> Option<&'a ShopGood> {
        if self.legacy {
            return pool.get(economy.sample(pool.len())?);
        }
        let rows = &self.season["charShopChessDatas"];
        let candidates = pool.iter().map(|good| {
            let id = &good.chess_id;
            (self.remaining(id), &rows[id]["chessLevel"])
        });
        economy
            .sample_stock(candidates, true)
            .map(|index| &pool[index])
    }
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

impl BoardCells {
    pub fn single_normal() -> Self {
        // 26-11-13 官方 battle_misc_table 中 AUTOCHESS.mapSettings.areaRect 的席位 0。
        Self {
            battlefield: cells(2..=6, 2..=10),
            character_bench: (-9..=0).collect(),
            equipment_bench: (-4..=0).collect(),
        }
    }
}

fn solo_boss_cells(first_row: i32) -> BTreeSet<i32> {
    let mut battlefield = cells(first_row..=first_row + 4, 2..=10);
    battlefield.insert(((first_row - 1) << 16) + 3);
    battlefield
}

fn cells(
    rows: std::ops::RangeInclusive<i32>,
    columns: std::ops::RangeInclusive<i32>,
) -> BTreeSet<i32> {
    rows.flat_map(|row| columns.clone().map(move |column| (row << 16) + column))
        .collect()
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

impl IntrinsicBonds {
    pub(super) fn ids<'a>(
        &self,
        season: &'a Value,
        chess_id: &str,
    ) -> impl Iterator<Item = &'a str> + use<'a> {
        let direct = season["charChessDataDict"][chess_id]["bondIds"]
            .array_items()
            .filter_map(Value::as_str);
        let diy = if self.solo_diy.is_empty() {
            None
        } else {
            let normal = normal_id(season, chess_id);
            self.solo_diy.get(normal).and_then(|id| {
                season["bondInfoDict"]
                    .as_object()?
                    .get_key_value(id)
                    .map(|(key, _)| key.as_str())
            })
        };
        let diy = diy.filter(|id| !direct.clone().any(|bond| bond == *id));
        direct.chain(diy)
    }

    pub(super) fn has_bond(&self, season: &Value, chess_id: &str, bond: &str) -> bool {
        self.ids(season, chess_id).any(|id| id == bond)
    }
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

    pub(super) fn set_other_character_copies(&mut self, counts: BTreeMap<String, usize>) {
        self.other_character_copies = counts;
    }

    pub(super) fn count_characters(&self, season: &Value, counts: &mut BTreeMap<String, usize>) {
        let held = self.characters.values().map(|unit| &unit.chess_id);
        for id in held.chain(&self.overflow_character_rewards) {
            let normal = normal_id(season, id);
            let copies = if season["charChessDataDict"][id]["isGolden"] == true {
                3
            } else {
                1
            };
            *counts.entry(normal.to_owned()).or_default() += copies;
        }
    }

    fn character_stock<'a>(&self, shop: &Shop<'a>) -> CharacterStock<'a> {
        let mut used = self.other_character_copies.clone();
        if !shop.data.is_legacy() {
            self.count_characters(shop.season, &mut used);
        }
        CharacterStock {
            season: shop.season,
            used,
            multi: shop.multi,
            legacy: shop.data.is_legacy(),
        }
    }

    pub(super) fn recruit_candidates(
        &self,
        context: &EffectContext<'_>,
        tier: i32,
        source: RecruitSource,
    ) -> RuleResult<Vec<ShopGood>> {
        let shop = Shop::for_effect(context)?;
        let mut candidates = shop.characters(tier, false)?;
        let mut stock = self.character_stock(&shop);
        if !matches!(source, RecruitSource::Reward) {
            for good in self.goods.values().filter(|good| good.chess_type == CHAR) {
                if good.is_frozen || matches!(source, RecruitSource::Exchange) {
                    stock.display(&good.chess_id);
                }
            }
        }
        candidates.retain(|good| stock.remaining(&good.chess_id) > 0);
        Ok(candidates)
    }

    pub(super) fn set_equipment_stock(&mut self, used: EquipmentStock) {
        self.equipment_stock_base = Some(used);
    }

    pub(super) fn count_equipment(&self, used: &mut EquipmentStock) {
        for item in self.equipment.values() {
            used.include(&item.chess_id);
        }
    }

    pub(super) fn reserve_equipment_reward(&mut self, chess_id: &str) {
        if let Some(used) = &mut self.equipment_stock_base {
            used.include(chess_id);
        }
    }

    pub(super) fn release_equipment_reward(&mut self, chess_id: &str) {
        if let Some(used) = &mut self.equipment_stock_base {
            used.release(chess_id);
        }
    }

    pub(super) fn equipment_stock(&self) -> Option<EquipmentStock> {
        let mut used = self.equipment_stock_base.clone()?;
        self.count_equipment(&mut used);
        Some(used)
    }

    pub(super) fn equipment_available(&self, season: &Value, chess_id: &str) -> bool {
        self.equipment_stock()
            .is_none_or(|used| used.weight(season, chess_id) > 0)
    }

    pub(super) fn sample_equipment<'a>(
        &mut self,
        season: &Value,
        cards: impl ExactSizeIterator<Item = &'a str>,
        account_for_offers: bool,
    ) -> Option<usize> {
        let mut used = some_or!(self.equipment_stock(), return self.sample(cards.len()));
        if account_for_offers {
            for good in self.goods.values().filter(|good| good.chess_type == EQUIP) {
                used.include(&good.chess_id);
            }
        }
        let rows = &season["trapShopChessDatas"];
        let candidates = cards.map(|id| (used.weight(season, id), &rows[id]["itemLevel"]));
        self.sample_stock(candidates, account_for_offers)
    }

    fn sample_stock<'a>(
        &mut self,
        candidates: impl Iterator<Item = (usize, &'a Value)>,
        draw_tier: bool,
    ) -> Option<usize> {
        let mut available: Vec<_> = candidates
            .enumerate()
            .filter(|(_, (weight, _))| *weight > 0)
            .collect();
        if draw_tier {
            // 货架先等概率抽一件确定阶次，再在同阶内按剩余份数加权。
            let (_, (_, tier)) = available[self.sample(available.len())?];
            available.retain(|(_, (_, level))| *level == tier);
        }
        let mut offset = self.sample(available.iter().map(|(_, (weight, _))| weight).sum())?;
        for (index, (weight, _)) in available {
            if offset < weight {
                return Some(index);
            }
            offset -= weight;
        }
        None
    }

    pub(super) fn active_bonds(&self) -> impl Iterator<Item = (&str, i64)> {
        self.bonds
            .iter()
            .filter(|(_, bond)| bond.is_active)
            .map(|(id, bond)| {
                (
                    id.as_str(),
                    i64::from(bond.stack_persist_cnt) + i64::from(bond.stack_tmp_cnt),
                )
            })
    }

    pub(super) fn record_bond_peaks(&mut self) {
        for (id, bond) in &self.bonds {
            if bond.is_active {
                let layers = i64::from(bond.stack_persist_cnt) + i64::from(bond.stack_tmp_cnt);
                let peak = self.bond_peaks.entry(id.clone()).or_default();
                *peak = (*peak).max(layers);
            }
        }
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

    pub fn use_solo_boss_board(&mut self, legacy_season: bool) -> bool {
        let normal = BoardCells::single_normal();
        let relative = solo_boss_cells(3);
        let absolute = solo_boss_cells(SOLO_BOSS_FIRST_ROW);
        let (target, shift) = if legacy_season {
            (relative.clone(), 1)
        } else if self.board_cells.battlefield == relative {
            (absolute, 14)
        } else {
            (absolute, 15)
        };
        if self.board_cells.battlefield == target {
            return false;
        }
        if self.board_cells.battlefield == normal.battlefield
            || (!legacy_season && self.board_cells.battlefield == relative)
        {
            for position in self.positions.values_mut().chain(&mut self.token_positions) {
                if self.board_cells.battlefield.contains(&position.position) {
                    position.position += shift << 16;
                }
            }
        }
        self.board_cells = BoardCells {
            battlefield: target,
            ..normal
        };
        true
    }

    pub fn use_solo_normal_board(&mut self, legacy_season: bool) -> bool {
        let normal = BoardCells::single_normal();
        let changed = self.board_cells.battlefield != normal.battlefield;
        let first_boss_row = if legacy_season {
            3
        } else {
            SOLO_BOSS_FIRST_ROW
        };
        let boss = solo_boss_cells(first_boss_row);
        if self.board_cells.battlefield == boss {
            let move_to_normal = |position: &mut Position| {
                if !boss.contains(&position.position) {
                    return true;
                }
                // The boss-only tile has no corresponding normal tile.
                let target = position.position - ((first_boss_row - 2) << 16);
                if !normal.battlefield.contains(&target) {
                    return false;
                }
                position.position = target;
                true
            };
            self.positions
                .retain(|_, position| move_to_normal(position));
            self.token_positions.retain_mut(move_to_normal);
        }
        self.board_cells = normal;
        self.fill_bench();
        changed
    }

    pub fn deployment_count(&self) -> usize {
        self.deployed_character_count() + self.token_positions.len()
    }

    fn deployed_character_count(&self) -> usize {
        self.positions
            .values()
            .filter(|position| self.board_cells.battlefield.contains(&position.position))
            .count()
    }

    pub(super) fn max_deployment(&self, season: &Value) -> usize {
        self.deployment_limit
            .max(
                season["constData"]["maxBattleChessCnt"]
                    .as_u64()
                    .and_then(|value| u8::try_from(value).ok())
                    .unwrap_or_default(),
            )
            .into()
    }

    pub(super) fn increase_deployment(&mut self, season: &Value, count: u8) -> RuleResult {
        RuleError::reject_if(
            self.max_deployment(season) >= usize::from(count),
            "卫戍协议部署上限已达到",
        )?;
        self.deployment_limit = count;
        Ok(())
    }

    fn reserve_count(&self, season: &Value) -> usize {
        let characters = self.characters.len() - self.deployed_character_count();
        if season.get("baseRewardDataList").is_some() {
            characters + self.equipment.len() - self.equipped_count()
        } else {
            characters
        }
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
            "shopRefresh" => {
                self.check_regular_shop()?;
                if self.free_refresh_cnt > 0 {
                    self.free_refresh_cnt -= 1;
                } else {
                    self.spend(self.refresh_price)?;
                }
                if !legacy {
                    // 手动刷新解除冻结，自动和技能补货仍须保留冻结栏位。
                    self.goods.clear();
                }
                self.restock(&shop, true, &[])?;
            }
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
            "shopUpgrade" => {
                self.check_regular_shop()?;
                let level = self.shop_level + 1;
                let target = shop.level(level)?;
                let price = number(target, "initialUpgradePrice")?;
                self.spend(self.upgrade_price)?;
                if !legacy {
                    let old_count = number(shop.level(self.shop_level)?, "charChessCount")?;
                    let new_count = number(target, "charChessCount")?;
                    let new_items = number(target, "itemCount")?;
                    self.reindex_shop_offers(old_count, new_count, new_items);
                }
                self.shop_level = level;
                self.upgrade_price = price;
                if let Some(counters) = &mut self.title_counters {
                    counters.shop_upgrades = counters.shop_upgrades.saturating_add(1);
                }
            }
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

    pub(super) fn receive_selected_equipment(
        &mut self,
        season: &Value,
        chess_id: &str,
        price: u8,
    ) -> RuleResult {
        RuleError::reject_if(
            !self.try_receive_equipment(season, chess_id, price)?,
            EQUIPMENT_RESERVE_FULL,
        )
    }

    pub(super) fn try_receive_equipment(
        &mut self,
        season: &Value,
        chess_id: &str,
        price: u8,
    ) -> RuleResult<bool> {
        let mut next = self.clone();
        next.spend(i32::from(price))?;
        if !next.try_acquire_equipment(season, chess_id)? {
            return Ok(false);
        }
        next.fill_bench();
        *self = next;
        Ok(true)
    }

    // 商店和指令在 EffectState 的候选态上执行，内部动作失败直接向外传播。
    pub(super) fn refresh_for_skill(
        &mut self,
        context: &EffectContext<'_>,
        preferred: &[ShopGood],
    ) -> RuleResult {
        self.check_regular_shop()?;
        let shop = Shop::for_effect(context)?;
        self.restock_targeted(&shop, preferred)
    }

    fn restock_targeted(&mut self, shop: &Shop<'_>, preferred: &[ShopGood]) -> RuleResult {
        RuleError::reject_if(preferred.is_empty(), "卫戍协议无可刷新的目标干员")?;
        self.restock(shop, false, preferred)?;
        // 冻结保留的同名商品和普通补位都不能单独满足定向刷新。
        if !self.goods.values().any(|good| {
            good.chess_type == CHAR
                && !good.is_frozen
                && preferred
                    .iter()
                    .any(|target| target.chess_id == good.chess_id)
        }) {
            return Err(RuleError::bad_request("卫戍协议无可刷新的干员栏位"));
        }
        Ok(())
    }

    pub(super) fn refresh_for_equipment_bond(
        &mut self,
        context: &EffectContext<'_>,
        bond: &str,
    ) -> RuleResult {
        self.check_regular_shop()?;
        let shop = Shop::for_effect(context)?;
        let candidates: Vec<_> = shop
            .characters(self.shop_level, false)?
            .into_iter()
            .filter(|good| {
                self.intrinsic
                    .has_bond(context.season, &good.chess_id, bond)
            })
            .collect();
        let count = number(shop.level(self.shop_level)?, "charChessCount")?;
        let mut preferred = Vec::new();
        let mut stock = self.character_stock(&shop);
        for _ in 0..count {
            let Some(good) = stock.draw(self, &candidates) else {
                break;
            };
            stock.display(&good.chess_id);
            preferred.push(good.clone());
        }
        self.goods.clear();
        self.restock_targeted(&shop, &preferred)
    }

    pub(super) fn special_equipment_offers(
        &mut self,
        season: &Value,
        level: i32,
        count: u8,
    ) -> RuleResult<BTreeMap<i32, ShopGood>> {
        let pool = equipment_candidates(season, level)?;
        Ok(sample_special_offers(pool, count, |remaining| {
            self.sample_equipment(
                season,
                remaining.iter().map(|good| good.chess_id.as_str()),
                false,
            )
        }))
    }

    pub(super) fn sacrifice_character(
        &mut self,
        context: &EffectContext<'_>,
        inst_id: i32,
    ) -> RuleResult {
        self.characters
            .remove(&inst_id)
            .or_bad_request("卫戍协议干员实例不存在")?;
        self.positions.remove(&inst_id);
        self.fill_bench();
        self.refresh_bonds(context.data, context.season, context.mode())
    }

    pub(super) fn refresh_equipment_for_skill(
        &mut self,
        context: &EffectContext<'_>,
    ) -> RuleResult {
        self.check_regular_shop()?;
        let shop = Shop::for_effect(context)?;
        let slots: Vec<_> = self
            .goods
            .values()
            .filter(|good| good.chess_type == EQUIP && !good.is_frozen)
            .map(|good| (good.slot_id, good.chess_id.clone()))
            .collect();
        let index = self
            .sample(slots.len())
            .or_bad_request("卫戍协议无可刷新的装备商品")?;
        let (slot_id, old_id) = &slots[index];
        let mut choices = shop.equipment(self.shop_level)?;
        choices.retain(|good| good.chess_id != *old_id);
        let index = self
            .sample_equipment(
                context.season,
                choices.iter().map(|good| good.chess_id.as_str()),
                true,
            )
            .or_bad_request("卫戍协议无可替换的装备商品")?;
        let mut good = choices.swap_remove(index);
        good.slot_id = *slot_id;
        self.goods.insert(good.slot_id, good);
        Ok(())
    }

    pub(super) fn promote_character(
        &mut self,
        context: &EffectContext<'_>,
        inst_id: i32,
    ) -> RuleResult {
        self.check_regular_shop()?;
        let shop = Shop::for_effect(context)?;
        let unit = self
            .characters
            .get(&inst_id)
            .or_bad_request("卫戍协议晋升目标不存在")?;
        let upgrade = text_opt(
            &context.season["charChessDataDict"][&unit.chess_id],
            "upgradeChessId",
        )
        .or_bad_request("卫戍协议干员无法晋升")?;
        self.promote_unit(&shop, inst_id, upgrade)?;
        self.finish_acquisition(&shop)
    }

    fn promote_unit(&mut self, shop: &Shop<'_>, inst_id: i32, upgrade: &str) -> RuleResult {
        if !shop.data.is_legacy() {
            // 规程晋升会退回原干员的装备，普通变换仍沿用原装备。
            self.characters
                .get_mut(&inst_id)
                .or_bad_request("卫戍协议晋升目标不存在")?
                .equip_inst_ids
                .clear();
        }
        self.change_character_identity(shop, inst_id, upgrade)?;
        self.reward_promotion(shop)?;
        Ok(())
    }

    fn resolve_round_projections(&mut self, shop: &Shop<'_>) -> RuleResult {
        let projections: Vec<_> = self
            .equipment
            .values()
            .filter(|item| is_round_projection(shop.season, &item.chess_id))
            .map(|item| item.inst_id)
            .collect();
        for item in projections {
            let unit = some_or!(
                self.characters
                    .values()
                    .find(|unit| unit.equip_inst_ids.contains(&item)),
                continue
            );
            let inst_id = unit.inst_id;
            let upgrade = text_opt(
                &shop.season["charChessDataDict"][&unit.chess_id],
                "upgradeChessId",
            );
            self.remove_equipment(item);
            if let Some(upgrade) = upgrade {
                self.promote_unit(shop, inst_id, upgrade)?;
            }
        }
        Ok(())
    }

    pub(super) fn transform_character_for_skill(
        &mut self,
        context: &EffectContext<'_>,
        inst_id: i32,
        chess_id: &str,
    ) -> RuleResult {
        let shop = Shop::for_effect(context)?;
        self.change_character_identity(&shop, inst_id, chess_id)?;
        self.refresh_bonds(shop.data, shop.season, shop.mode)
    }

    pub(super) fn remove_and_grant_for_skill(
        &mut self,
        context: &EffectContext<'_>,
        inst_id: i32,
        chess_id: &str,
    ) -> RuleResult {
        self.characters
            .remove(&inst_id)
            .or_bad_request("卫戍协议移除目标不存在")?;
        self.positions.remove(&inst_id);
        self.grant_character(context, chess_id)
    }

    fn change_character_identity(
        &mut self,
        shop: &Shop<'_>,
        inst_id: i32,
        chess_id: &str,
    ) -> RuleResult {
        RuleError::reject_if(
            !shop.squad.contains_key(normal_id(shop.season, chess_id)),
            "卫戍协议变换干员不在本局棋池",
        )?;
        let identifier = number(&shop.season["charChessDataDict"][chess_id], "identifier")?;
        let sold_price = number(shop.char_price(chess_id)?, "chessSoldPrice")?;
        let replacement_inst_id = self.allocate_id()?;
        let mut unit = self
            .characters
            .remove(&inst_id)
            .or_bad_request("卫戍协议变换目标不存在")?;
        unit.inst_id = replacement_inst_id;
        unit.chess_id = chess_id.to_owned();
        unit.chess_identifier = identifier;
        unit.sold_price = sold_price;
        if let Some(mut position) = self.positions.remove(&inst_id) {
            position.inst_id = replacement_inst_id;
            self.positions.insert(replacement_inst_id, position);
        }
        self.token_positions
            .retain(|token| token.inst_id != inst_id);
        self.characters.insert(replacement_inst_id, unit);
        Ok(())
    }

    pub(super) fn copy_character_for_skill(
        &mut self,
        context: &EffectContext<'_>,
        inst_id: i32,
    ) -> RuleResult {
        let shop = Shop::for_effect(context)?;
        let source = self
            .characters
            .get(&inst_id)
            .cloned()
            .or_bad_request("卫戍协议复制目标不存在")?;
        let acquired = self
            .try_acquire_character(&shop, &source.chess_id)?
            .ok_or_else(|| RuleError::bad_request(CHARACTER_RESERVE_FULL))?;
        let mut copied_equipment = Vec::with_capacity(source.equip_inst_ids.len());
        for id in &source.equip_inst_ids {
            let mut equipment = self
                .equipment
                .get(id)
                .cloned()
                .or_internal("缺少卫戍协议复制目标的装备")?;
            RuleError::reject_if(
                !self.equipment_available(context.season, &equipment.chess_id),
                "卫戍协议装备调配池已用尽",
            )?;
            equipment.inst_id = self.allocate_id()?;
            copied_equipment.push(equipment.inst_id);
            self.receive_equipment(equipment);
        }
        self.characters
            .get_mut(&acquired.inst_id)
            .or_internal("缺少卫戍协议获得的棋子")?
            .equip_inst_ids = copied_equipment;
        self.finish_acquisition(&shop)
    }

    fn finish_acquisition(&mut self, shop: &Shop<'_>) -> RuleResult {
        self.fill_bench();
        self.refresh_bonds(shop.data, shop.season, shop.mode)
    }

    pub(super) fn try_grant_character(
        &mut self,
        context: &EffectContext<'_>,
        chess_id: &str,
    ) -> RuleResult<bool> {
        let shop = Shop::for_effect(context)?;
        RuleError::reject_if(
            !shop.squad.contains_key(normal_id(shop.season, chess_id)),
            "卫戍协议奖励干员不在本局棋池",
        )?;
        if self.try_acquire_character(&shop, chess_id)?.is_none() {
            return Ok(false);
        }
        self.finish_acquisition(&shop)?;
        Ok(true)
    }

    pub(super) fn grant_character(
        &mut self,
        context: &EffectContext<'_>,
        chess_id: &str,
    ) -> RuleResult {
        RuleError::reject_if(
            !self.try_grant_character(context, chess_id)?,
            CHARACTER_RESERVE_FULL,
        )
    }

    pub(super) fn reward_candidates(
        &self,
        context: &EffectContext<'_>,
        tier: i32,
    ) -> RuleResult<Vec<ShopGood>> {
        self.recruit_candidates(context, tier, RecruitSource::Reward)
    }

    pub(super) fn draw_reward_character(
        &mut self,
        context: &EffectContext<'_>,
        pool: &[ShopGood],
    ) -> RuleResult<Option<String>> {
        let shop = Shop::for_effect(context)?;
        let stock = self.character_stock(&shop);
        Ok(stock.draw(self, pool).map(|good| good.chess_id.clone()))
    }

    pub(super) fn draw_reward_equipment(
        &mut self,
        context: &EffectContext<'_>,
        tier: i32,
    ) -> RuleResult<Option<String>> {
        let shop = Shop::for_effect(context)?;
        let mut candidates = shop.equipment(tier)?;
        candidates.retain(|good| {
            context.season["trapShopChessDatas"][&good.chess_id]["itemLevel"].as_i64()
                == Some(i64::from(tier))
        });
        Ok(self
            .sample_equipment(
                context.season,
                candidates.iter().map(|good| good.chess_id.as_str()),
                false,
            )
            .map(|index| candidates[index].chess_id.clone()))
    }

    pub(super) fn draw_equipment_up_to(
        &mut self,
        season: &Value,
        tier: i32,
    ) -> RuleResult<Option<String>> {
        let choices = equipment_candidates(season, tier)?;
        Ok(self
            .sample_equipment(
                season,
                choices.iter().map(|good| good.chess_id.as_str()),
                false,
            )
            .map(|index| choices[index].chess_id.clone()))
    }

    pub(super) fn grant_coin(&mut self, count: i32) -> RuleResult {
        self.coin = super::effects::add_coin(self.coin, count)?;
        Ok(())
    }

    pub(super) fn grant_free_refreshes(&mut self, count: i32) -> RuleResult {
        self.free_refresh_cnt = self
            .free_refresh_cnt
            .checked_add(count)
            .filter(|total| *total <= i32::from(i8::MAX))
            .or_internal("卫戍协议免费刷新数量超限")?;
        Ok(())
    }

    pub(super) fn grant_preferential_refresh(&mut self, mode: &Value, bond: &str) -> RuleResult {
        self.grant_free_refreshes(1)?;
        if self.recruitment_bond_available(mode, bond) {
            self.preferential_refreshes.push_back(bond.to_owned());
        }
        Ok(())
    }

    pub(super) fn swap_sold_character(
        &mut self,
        context: &EffectContext<'_>,
        inst_id: i32,
    ) -> RuleResult<Option<String>> {
        let unit = some_or!(self.characters.get(&inst_id), return Ok(None));
        let shop = Shop::for_effect(context)?;
        if normal_id(shop.season, &unit.chess_id) != unit.chess_id
            || context.season["charShopChessDatas"][&unit.chess_id].is_null()
        {
            return Ok(None);
        }
        let slots: Vec<_> = self
            .goods
            .iter()
            .filter(|(_, good)| good.chess_type == CHAR && good.chess_id != unit.chess_id)
            .map(|(slot, _)| *slot)
            .collect();
        let index = some_or!(self.sample(slots.len()), return Ok(None));
        let current = self
            .goods
            .remove(&slots[index])
            .expect("sampled existing shop slot");
        let unit = self
            .characters
            .remove(&inst_id)
            .expect("validated character");
        self.positions.remove(&inst_id);
        let price = number(shop.char_price(&unit.chess_id)?, "purchasePrice")?;
        let mut replacement = offer(
            &unit.chess_id,
            &context.season["charChessDataDict"][&unit.chess_id],
            CHAR,
            price,
        )?;
        replacement.slot_id = current.slot_id;
        replacement.is_frozen = current.is_frozen;
        self.goods.insert(replacement.slot_id, replacement);
        if let Some(counters) = &mut self.title_counters {
            counters.characters_sold = counters.characters_sold.saturating_add(1);
        }
        self.finish_acquisition(&shop)?;
        Ok(Some(current.chess_id))
    }

    pub(super) fn grant_bond_refresh(&mut self, bond_id: &str, count: i32) -> RuleResult {
        let minimum = u8::try_from(count)
            .ok()
            .filter(|count| *count > 0)
            .or_internal("无效的卫戍协议阵营保底刷新数量")?;
        RuleError::internal_if(bond_id.is_empty(), "无效的卫戍协议阵营保底刷新")?;
        self.bond_refreshes.push_back(BondRefresh {
            bond_id: bond_id.to_owned(),
            minimum,
        });
        Ok(())
    }

    pub(super) fn recruitment_bond_available(&self, mode: &Value, id: &str) -> bool {
        !self.opening_bans.contains(id) && Self::mode_effect_available(mode, id)
    }

    fn mode_effect_available(mode: &Value, id: &str) -> bool {
        !mode["inactiveBondIdList"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(id)))
    }

    fn opening_bans_only_restrict_pool(data: &AutoChessData, season: &Value) -> bool {
        // Regulation opening choices restrict the card pool, not the underlying bond.
        [
            super::data::VERSION_ID,
            super::data::REGULATION_EXPANSION_ID,
        ]
        .into_iter()
        .any(|version| {
            data.season(super::data::ACTIVITY_ID, version)
                .is_some_and(|current| std::ptr::eq(current, season))
        })
    }

    fn board_bond_available(
        &self,
        data: &AutoChessData,
        season: &Value,
        mode: &Value,
        id: &str,
    ) -> bool {
        Self::mode_effect_available(mode, id)
            && (!self.opening_bans.contains(id)
                || Self::opening_bans_only_restrict_pool(data, season))
    }

    pub(super) fn layer_grant_bond_available(
        &self,
        data: &AutoChessData,
        season: &Value,
        mode: &Value,
        id: &str,
    ) -> bool {
        self.board_bond_available(data, season, mode, id)
    }

    pub(super) fn grant_bond_layers(
        &mut self,
        context: &EffectContext<'_>,
        ids: impl IntoIterator<Item = impl AsRef<str>>,
        count: i32,
    ) -> RuleResult {
        let season = context.season;
        let mut updated = self.bonds.clone();
        for id in ids {
            let id = id.as_ref();
            let row = &season["bondInfoDict"][id];
            if !self.layer_grant_bond_available(context.data, season, context.mode(), id)
                || row["noStack"] == true
            {
                continue;
            }
            let identifier = number(row, "identifier")?;
            let bond = updated.entry(id.to_owned()).or_insert(BondStatus {
                bond_identifier: identifier,
                ..BondStatus::default()
            });
            bond.stack_persist_cnt = bond.stack_persist_cnt.saturating_add(count).clamp(0, 999);
        }
        self.bonds = updated;
        Ok(())
    }

    pub(super) fn character_bond_ids<'a>(
        &self,
        season: &'a Value,
        unit: &Character,
    ) -> BTreeSet<&'a str> {
        let mut bonds: BTreeSet<_> = self.intrinsic.ids(season, &unit.chess_id).collect();
        let equipped: Vec<_> = unit
            .equip_inst_ids
            .iter()
            .filter_map(|id| self.equipment.get(id))
            .map(|item| &season["trapChessDataDict"][&item.chess_id])
            .collect();
        if equipped.iter().any(|item| item["canGiveBond"] == true) {
            bonds.extend(
                equipped
                    .into_iter()
                    .filter_map(|item| item["giveBondId"].as_str())
                    .filter(|id| !id.is_empty() && season["bondInfoDict"].get(id).is_some()),
            );
        }
        bonds
    }

    pub(super) fn refresh_item_bonds(&mut self, context: &EffectContext<'_>) -> RuleResult {
        if self.equipment_bonds_dirty {
            self.refresh_bonds(context.data, context.season, context.mode())?;
        }
        Ok(())
    }

    pub(super) fn refresh_bonds(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        mode: &Value,
    ) -> RuleResult {
        let catalogue = object(&season["bondInfoDict"])?;
        let memberships: BTreeMap<_, _> = self
            .characters
            .values()
            .map(|unit| (unit.inst_id, self.character_bond_ids(season, unit)))
            .collect();
        let mut bonds = BTreeMap::new();
        for (id, record) in catalogue {
            if !self.board_bond_available(data, season, mode, id) {
                continue;
            }
            let template = record["activeConditionTemplate"].str_or_empty();
            let scope = &record["activeCondition"];
            let golden = template == "count_threshold_upward_golden"
                || scope.as_str() == Some("BOARD_ALL_CHESS")
                || scope.as_i64() == Some(3);
            let downward = template == "count_threshold_downward";
            let board_and_deck =
                scope.as_str() == Some("BOARD_AND_DECK") || scope.as_i64() == Some(1);
            // 规程用 scope 表示备战席，即使 isActiveInDeck 为 false。旧版仍以标志为先。
            let include_bench = !(downward || golden)
                && ((!data.is_legacy() && board_and_deck)
                    || record["isActiveInDeck"].as_bool().unwrap_or(board_and_deck));
            let counted = self.characters.values().filter(|unit| {
                if !(self.is_deployed(unit.inst_id)
                    || include_bench && self.in_reserve(unit.inst_id))
                {
                    return false;
                }
                let chess = &season["charChessDataDict"][&unit.chess_id];
                if golden {
                    chess["isGolden"].as_bool() == Some(true)
                } else {
                    memberships[&unit.inst_id].contains(id.as_str())
                }
            });
            let char_cnt = if golden {
                // Elite-only thresholds count every deployed elite, including duplicates.
                counted.count()
            } else {
                // Normal and elite versions of one operator count once, including for 独行.
                counted
                    .map(|unit| normal_id(season, &unit.chess_id))
                    .collect::<BTreeSet<_>>()
                    .len()
            } as i32;
            let previous = self.bonds.get(id);
            let stack_persist_cnt = previous.map(|bond| bond.stack_persist_cnt).unwrap_or(0);
            let stack_tmp_cnt = previous.map(|bond| bond.stack_tmp_cnt).unwrap_or(0);
            // 最后一名匹配单位离场时须显式通知失活，省略字段无法清除已有状态。
            if char_cnt == 0
                && stack_persist_cnt == 0
                && stack_tmp_cnt == 0
                && !(downward && previous.is_some())
            {
                continue;
            }
            let active_count = number(record, "activeCount")?;
            let is_active = if downward {
                let threshold = record["activeParamList"][1]
                    .as_str()
                    .and_then(|value| value.parse::<i32>().ok())
                    .or_internal("无效的卫戍协议盟约生效人数")?;
                char_cnt >= active_count && char_cnt < threshold
            } else {
                char_cnt >= active_count
            };
            bonds.insert(
                id.clone(),
                BondStatus {
                    bond_identifier: number(record, "identifier")?,
                    stack_persist_cnt,
                    stack_tmp_cnt,
                    char_cnt,
                    is_active,
                },
            );
        }
        // 调和是盟约激活加成，独立于佩戴者通过转职装备贡献的实际人数。
        if !data.is_legacy() && bonds.get("maniShip").is_some_and(|bond| bond.is_active) {
            let bonus = super::effects::harmony_bonus(season)?;
            for (id, bond) in &mut bonds {
                if bond.char_cnt > 0 && data.shared["bondInfoDict"][id]["isPower"] == true {
                    bond.char_cnt += bonus;
                    bond.is_active = bond.char_cnt >= number(&catalogue[id], "activeCount")?;
                }
            }
        }
        self.bonds = bonds;
        self.equipment_bonds_dirty = false;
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

    fn reindex_shop_offers(&mut self, old_chars: i32, new_chars: i32, new_items: i32) {
        // 扩容只加空槽，不能补发售罄商品或取消冻结。
        self.goods = std::mem::take(&mut self.goods)
            .into_iter()
            .filter_map(|(old_slot, mut good)| {
                let slot = if old_slot < old_chars {
                    (old_slot < new_chars).then_some(old_slot)?
                } else {
                    let index = old_slot - old_chars;
                    (index < new_items).then_some(new_chars + index)?
                };
                good.slot_id = slot;
                Some((slot, good))
            })
            .collect();
    }

    fn restock(&mut self, shop: &Shop<'_>, manual: bool, preferred: &[ShopGood]) -> RuleResult {
        let level = shop.level(self.shop_level)?;
        let char_count = number(level, "charChessCount")?;
        let item_count = number(level, "itemCount")?;
        let total = char_count
            .checked_add(item_count)
            .filter(|total| *total <= i32::from(u8::MAX))
            .or_internal("无效的卫戍协议商店槽位数")?;
        let characters = shop.characters(self.shop_level, false)?;
        let equipment = shop.equipment(self.shop_level)?;
        self.goods
            .retain(|slot, good| good.is_frozen && *slot < total);
        let mut stock = self.character_stock(shop);
        for good in self.goods.values().filter(|good| good.chess_type == CHAR) {
            stock.display(&good.chess_id);
        }
        let vacancies: Vec<_> = (0..total)
            .filter(|slot| !self.goods.contains_key(slot))
            .collect();
        let frozen_char_count = self
            .goods
            .values()
            .filter(|good| good.chess_type == CHAR)
            .count() as i32;
        let char_vacancies =
            ((char_count - frozen_char_count).max(0) as usize).min(vacancies.len());
        let preference = manual
            .then(|| self.preferential_refreshes.pop_front())
            .flatten();
        let mut guaranteed = Vec::new();
        let guaranteed_slots = if let Some(bond) = &preference {
            guaranteed.extend(
                characters
                    .iter()
                    .filter(|good| self.intrinsic.has_bond(shop.season, &good.chess_id, bond))
                    .cloned(),
            );
            if guaranteed.is_empty() {
                0
            } else {
                char_vacancies
            }
        } else if let Some(refresh) = self.bond_refreshes.front().filter(|_| manual) {
            let matching = |good: &ShopGood| {
                good.chess_type == CHAR
                    && self
                        .intrinsic
                        .has_bond(shop.season, &good.chess_id, &refresh.bond_id)
            };
            let frozen_matches = self.goods.values().filter(|good| matching(good)).count();
            let needed = usize::from(refresh.minimum).saturating_sub(frozen_matches);
            guaranteed.extend(characters.iter().filter(|good| matching(good)).cloned());
            // 冻结或池内余量不足时，次数保留至下次符合条件的手动刷新。
            let enough = if stock.legacy {
                !guaranteed.is_empty()
            } else {
                guaranteed
                    .iter()
                    .map(|good| stock.remaining(&good.chess_id))
                    .sum::<usize>()
                    >= needed
            };
            if needed == 0 || (needed <= char_vacancies && enough) {
                self.bond_refreshes.pop_front();
                needed
            } else {
                0
            }
        } else {
            0
        };
        let miracle = if stock.legacy || vacancies.is_empty() {
            Default::default()
        } else {
            miracle_refresh(shop.season, self)?
        };
        // 奇迹占最右侧可补栏位，保留冻结商品和定向干员位。
        let miracle_slot = vacancies.last().copied().filter(|_| miracle.same_tier);
        let same_tier = if miracle_slot.is_some() {
            shop.characters(self.shop_level, true)?
        } else {
            Vec::new()
        };
        let mut restocked = false;
        for (index, slot) in vacancies.into_iter().enumerate() {
            let miracle_draw = |economy: &mut Self| {
                (Some(slot) == miracle_slot)
                    .then(|| stock.draw(economy, &same_tier))
                    .flatten()
            };
            let offer = if index < char_vacancies {
                let preferred = preferred
                    .get(index)
                    .filter(|good| stock.remaining(&good.chess_id) > 0);
                let good = preferred
                    .or_else(|| {
                        if index < guaranteed_slots {
                            stock.draw(self, &guaranteed)
                        } else {
                            None
                        }
                    })
                    .or_else(|| miracle_draw(self))
                    .or_else(|| stock.draw(self, &characters));
                if let Some(good) = good {
                    stock.display(&good.chess_id);
                }
                good
            } else {
                miracle_draw(self).or_else(|| {
                    self.sample_equipment(
                        shop.season,
                        equipment.iter().map(|good| good.chess_id.as_str()),
                        true,
                    )
                    .map(|i| &equipment[i])
                })
            };
            if let Some(mut offer) = offer.cloned() {
                restocked = true;
                offer.slot_id = slot;
                offer.is_frozen = false;
                self.goods.insert(slot, offer);
            }
        }
        if restocked
            && miracle.free_basis_points > 0
            && self.free_refresh_cnt == 0
            && self
                .sample(10_000)
                .is_some_and(|roll| roll < miracle.free_basis_points)
        {
            self.grant_free_refreshes(1)?;
        }
        self.refresh_seq = self
            .refresh_seq
            .checked_add(1)
            .or_internal("卫戍协议商店刷新序号已用尽")?;
        Ok(())
    }

    fn buy(
        &mut self,
        shop: &Shop<'_>,
        slot: i32,
        special: bool,
    ) -> RuleResult<Option<CharacterMerge>> {
        if !special {
            self.check_regular_shop()?;
        }
        let good = if special {
            self.special_goods.remove(&slot)
        } else {
            self.goods.remove(&slot)
        }
        .or_bad_request("卫戍协议商店商品已不存在")?;
        self.spend(good.price)?;
        if special {
            self.special_choices_remaining = self.special_choices_remaining.saturating_sub(1);
            if self.special_choices_remaining == 0 || self.special_goods.is_empty() {
                self.special_goods = self.pending_promotion_shops.pop_front().unwrap_or_default();
                self.special_choices_remaining =
                    self.pending_special_choices.pop_front().unwrap_or(0);
            }
        }
        // 战术直接交付成品，不能先领初始棋子，否则会吞掉已有同名材料。
        match good.chess_type {
            CHAR => {
                let row = &shop.season["charChessDataDict"][&good.chess_id];
                let upgrade = text_opt(row, "upgradeChessId")
                    .filter(|_| !special && self.pending_character_upgrades > 0);
                let acquired = self
                    .try_acquire_character(shop, upgrade.unwrap_or(&good.chess_id))?
                    .ok_or_else(|| RuleError::bad_request(CHARACTER_RESERVE_FULL))?;
                if upgrade.is_some() {
                    self.reward_promotion(shop)?;
                    self.pending_character_upgrades -= 1;
                }
                Ok(acquired.merge)
            }
            EQUIP => {
                let row = &shop.season["trapChessDataDict"][&good.chess_id];
                let upgrade = text_opt(row, "upgradeChessId")
                    .filter(|_| !special && self.pending_equipment_upgrades > 0);
                if !self.try_acquire_equipment(shop.season, upgrade.unwrap_or(&good.chess_id))? {
                    return Err(RuleError::bad_request(EQUIPMENT_RESERVE_FULL));
                }
                if upgrade.is_some() {
                    self.reward_equipment_promotion(shop.season)?;
                    self.pending_equipment_upgrades -= 1;
                }
                Ok(None)
            }
            _ => Err(RuleError::internal("未支持的卫戍协议商店商品类型")),
        }
    }

    fn try_acquire_character(
        &mut self,
        shop: &Shop<'_>,
        chess_id: &str,
    ) -> RuleResult<Option<AcquiredCharacter>> {
        let acquired = chess_id;
        let mut chess_id = chess_id;
        let row = &shop.season["charChessDataDict"][chess_id];
        let copies = merge_material_count(row)?;
        let duplicates = self
            .characters
            .values()
            .filter(|unit| unit.chess_id == chess_id)
            .map(|unit| unit.inst_id);
        let promotion = text_opt(row, "upgradeChessId").and_then(|upgrade| {
            promotion_materials(copies, duplicates, |id| self.is_deployed(id))
                .map(|ids| (upgrade, ids))
        });
        let mut placement = None;
        let mut materials = Vec::new();
        if let Some((upgrade, ids)) = &promotion {
            chess_id = *upgrade;
            placement = self.positions.get(&ids[0]).copied();
            for &id in ids {
                self.characters.remove(&id);
                if let Some(position) = self.positions.remove(&id) {
                    materials.push(position.position);
                }
            }
        } else if self.reserve_count(shop.season) >= limit(shop.season, "maxDeckChessCnt")? {
            return Ok(None);
        }
        let inst_id = self.allocate_id()?;
        let price = shop.char_price(chess_id)?;
        let unit = Character {
            inst_id,
            chess_id: chess_id.to_string(),
            chess_identifier: number(&shop.season["charChessDataDict"][chess_id], "identifier")?,
            equip_inst_ids: Vec::new(),
            sold_price: number(price, "chessSoldPrice")?,
        };
        if let Some(mut position) = placement {
            position.inst_id = inst_id;
            self.positions.insert(inst_id, position);
        }
        let chess_identifier = unit.chess_identifier;
        self.characters.insert(inst_id, unit);
        if let Some(counters) = &mut self.title_counters {
            for bond in self.intrinsic.ids(shop.season, acquired) {
                let count = counters
                    .recruits_by_bond
                    .entry(bond.to_owned())
                    .or_default();
                *count = count.saturating_add(1);
            }
        }
        // 临时调度抽取时，精锐已经占用三份库存。
        if promotion.is_some() {
            self.reward_promotion(shop)?;
        }
        let merge = (copies >= 2 && materials.len() == copies).then_some(CharacterMerge {
            chess_identifier,
            positions: materials,
        });
        if let Some(event) = &merge {
            self.character_merges.push(event.clone());
        }
        Ok(Some(AcquiredCharacter { inst_id, merge }))
    }

    fn reward_promotion(&mut self, shop: &Shop<'_>) -> RuleResult {
        self.open_promotion_shop(shop)?;
        let extra = self.promotion_bonus.as_mut().map_or(0, |bonus| {
            if bonus.before_award == 0 {
                return 0;
            }
            bonus.before_award -= 1;
            if bonus.before_award == 0 {
                bonus.extra_choices
            } else {
                0
            }
        });
        for _ in 0..extra {
            self.open_promotion_shop(shop)?;
        }
        if let Some(counters) = &mut self.title_counters {
            counters.character_promotions = counters.character_promotions.saturating_add(1);
        }
        Ok(())
    }

    fn open_promotion_shop(&mut self, shop: &Shop<'_>) -> RuleResult {
        let tier = (self.shop_level + 1).min(shop.max_level);
        let mut choices = shop.characters(tier, true)?;
        let stock = self.character_stock(shop);
        let mut offers = BTreeMap::new();
        for slot in 0..3 {
            let mut choice = some_or!(stock.draw(self, &choices).cloned(), break);
            choices.retain(|good| good.chess_id != choice.chess_id);
            choice.slot_id = slot;
            choice.price = 0;
            offers.insert(slot, choice);
        }
        if shop.data.is_legacy() {
            self.special_goods.extend(offers);
        } else {
            self.enqueue_special_goods(offers);
        }
        Ok(())
    }

    pub(super) fn enqueue_special_goods(&mut self, offers: BTreeMap<i32, ShopGood>) {
        self.enqueue_special_choices(offers, 1);
    }

    pub(super) fn enqueue_special_choices(&mut self, offers: BTreeMap<i32, ShopGood>, choices: u8) {
        if offers.is_empty() || choices == 0 {
            return;
        }
        if self.special_goods.is_empty() {
            self.special_goods = offers;
            self.special_choices_remaining = choices;
        } else {
            self.pending_special_choices
                .resize(self.pending_promotion_shops.len(), 1);
            self.pending_promotion_shops.push_back(offers);
            self.pending_special_choices.push_back(choices);
        }
    }

    fn equipment_reserve_full(&self, season: &Value) -> RuleResult<bool> {
        Ok(if season.get("baseRewardDataList").is_some() {
            self.reserve_count(season) >= limit(season, "maxDeckChessCnt")?
        } else {
            self.equipment.len() - self.equipped_count()
                >= limit(season, "maxDeckEquipmentChessCnt")?
        })
    }

    fn try_acquire_equipment(&mut self, season: &Value, chess_id: &str) -> RuleResult<bool> {
        // 已上架的商品可在其他席位用尽共享库存后买入。
        let rows = &season["trapChessDataDict"];
        let row = &rows[chess_id];
        let copies = merge_material_count(row)?;
        let duplicates: Vec<_> = self
            .equipment
            .values()
            .filter(|unit| unit.chess_id == chess_id)
            .map(|unit| unit.inst_id)
            .take(copies)
            .collect();
        let mut id = chess_id;
        if let Some(upgrade) =
            text_opt(row, "upgradeChessId").filter(|_| copies > 0 && duplicates.len() >= copies)
        {
            id = upgrade;
            for duplicate in duplicates {
                self.remove_equipment(duplicate);
            }
        }
        // 进阶成品也要入仓，只有未佩戴的材料会腾出格位。
        if self.equipment_reserve_full(season)? {
            return Ok(false);
        }
        let inst_id = self.allocate_id()?;
        self.receive_equipment(Equipment {
            inst_id,
            chess_id: id.to_string(),
            chess_identifier: number(&rows[id], "identifier")?,
            coin_jar_rounds: 0,
        });
        if id != chess_id {
            self.reward_equipment_promotion(season)?;
        }
        Ok(true)
    }

    fn receive_equipment(&mut self, equipment: Equipment) {
        self.equipment.insert(equipment.inst_id, equipment);
        if let Some(counters) = &mut self.title_counters {
            counters.equipment_obtained = counters.equipment_obtained.saturating_add(1);
        }
    }

    fn reward_equipment_promotion(&mut self, season: &Value) -> RuleResult {
        let bonus = some_or!(&mut self.equipment_promotion_bonus, return Ok(()));
        if bonus.before_award == 0 {
            return Ok(());
        }
        bonus.before_award -= 1;
        if bonus.before_award != 0 {
            return Ok(());
        }
        let count = bonus.extra_choices;
        let offers =
            self.special_equipment_offers(season, self.shop_level.saturating_add(1), count)?;
        self.enqueue_special_goods(offers);
        Ok(())
    }

    pub(super) fn deployed(&self) -> impl Iterator<Item = &Character> {
        self.characters
            .values()
            .filter(move |unit| self.is_deployed(unit.inst_id))
    }

    pub(super) fn is_deployed(&self, inst_id: i32) -> bool {
        self.positions
            .get(&inst_id)
            .is_some_and(|position| self.board_cells.battlefield.contains(&position.position))
    }

    pub(super) fn in_reserve(&self, inst_id: i32) -> bool {
        self.positions.get(&inst_id).is_some_and(|position| {
            self.board_cells
                .character_bench
                .contains(&position.position)
        })
    }

    fn equipped_count(&self) -> usize {
        self.characters
            .values()
            .map(|unit| unit.equip_inst_ids.len())
            .sum()
    }

    fn equipped_ids(&self) -> BTreeSet<i32> {
        self.characters
            .values()
            .flat_map(|unit| unit.equip_inst_ids.iter().copied())
            .collect()
    }

    pub(super) fn discard_overflow_equipment(&mut self) {
        self.fill_bench();
        let equipped = self.equipped_ids();
        self.equipment
            .retain(|id, _| self.positions.contains_key(id) || equipped.contains(id));
    }

    fn fill_bench(&mut self) {
        self.token_positions.retain(|token| {
            self.positions
                .get(&token.inst_id)
                .is_some_and(|host| self.board_cells.battlefield.contains(&host.position))
        });
        self.fill_missing_bench();
    }

    fn fill_missing_bench(&mut self) {
        let missing_characters: Vec<_> = self
            .characters
            .keys()
            .filter(|id| !self.positions.contains_key(id))
            .copied()
            .collect();
        let equipped = self.equipped_ids();
        let missing_equipment: Vec<_> = self
            .equipment
            .keys()
            .filter(|id| !self.positions.contains_key(id) && !equipped.contains(id))
            .copied()
            .collect();
        let occupied: BTreeSet<_> = self
            .positions
            .values()
            .map(|position| (position.chess_type, position.position))
            .collect();
        for (inst_ids, bench, chess_type) in [
            (missing_characters, &self.board_cells.character_bench, CHAR),
            (missing_equipment, &self.board_cells.equipment_bench, EQUIP),
        ] {
            let free = bench
                .iter()
                .rev()
                .filter(|cell| !occupied.contains(&(chess_type, **cell)));
            for (inst_id, position) in inst_ids.into_iter().zip(free) {
                self.positions.insert(
                    inst_id,
                    Position {
                        inst_id,
                        position: *position,
                        direction: 1,
                        chess_type,
                    },
                );
            }
        }
    }

    fn remove_equipment(&mut self, inst_id: i32) {
        self.equipment.remove(&inst_id);
        self.positions.remove(&inst_id);
        for unit in self.characters.values_mut() {
            let equipped_before = unit.equip_inst_ids.len();
            unit.equip_inst_ids.retain(|id| *id != inst_id);
            self.equipment_bonds_dirty |= equipped_before != unit.equip_inst_ids.len();
        }
    }

    pub(super) fn equipment_on_bench(&self, id: i32) -> bool {
        self.equipment.contains_key(&id)
            && self.positions.get(&id).is_some_and(|position| {
                position.chess_type == EQUIP
                    && self
                        .board_cells
                        .equipment_bench
                        .contains(&position.position)
            })
            && !self
                .characters
                .values()
                .any(|unit| unit.equip_inst_ids.contains(&id))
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

    fn use_equip(&mut self, data: &AutoChessData, season: &Value, args: &Value) -> RuleResult {
        let char_id = argument(args, "charChessInstId")?;
        let equip_id = argument(args, "equipChessInstId")?;
        RuleError::reject_if(!self.equipment_on_bench(equip_id), "卫戍协议装备实例不可用")?;
        let changing = flag(args, "isChangeEquip")?;
        let unit = self
            .characters
            .get(&char_id)
            .or_bad_request("卫戍协议干员实例不存在")?;
        let replaced = if changing {
            let replaced = argument(args, "unloadInstId")?;
            RuleError::reject_if(
                !unit.equip_inst_ids.contains(&replaced),
                "指定卫戍协议装备未佩戴",
            )?;
            Some(replaced)
        } else {
            None
        };
        let items = &season["trapChessDataDict"];
        let incoming = &self.equipment[&equip_id].chess_id;
        let incoming_row = &items[incoming];
        if !data.is_legacy() && incoming_row["canFuse"] == true {
            if let Some((mate_id, result)) = incoming_row["fuseWith"]
                .as_str()
                .zip(incoming_row["fuseResult"].as_str())
                .and_then(|(mate, result)| {
                    let row = &items[mate];
                    if row["canFuse"] != true
                        || row["fuseWith"] != *incoming
                        || row["fuseResult"] != result
                        || result == incoming
                        || result == mate
                    {
                        return None;
                    }
                    unit.equip_inst_ids
                        .iter()
                        .copied()
                        .find(|id| {
                            replaced.is_none_or(|replaced| replaced == *id)
                                && self
                                    .equipment
                                    .get(id)
                                    .is_some_and(|item| item.chess_id == mate)
                        })
                        .map(|id| (id, result))
                })
            {
                let identifier = number(&items[result], "identifier")?;
                let fused_inst = self.allocate_id()?;
                self.equipment.remove(&mate_id);
                self.equipment.remove(&equip_id);
                self.positions.remove(&equip_id);
                self.receive_equipment(Equipment {
                    inst_id: fused_inst,
                    chess_id: result.to_owned(),
                    chess_identifier: identifier,
                    coin_jar_rounds: 0,
                });
                let unit = self
                    .characters
                    .get_mut(&char_id)
                    .expect("validated carrier");
                if let Some(index) = unit.equip_inst_ids.iter_mut().find(|id| **id == mate_id) {
                    *index = fused_inst;
                }
                if let Some(counters) = &mut self.title_counters {
                    counters.equipment_uses = counters.equipment_uses.saturating_add(1);
                }
                return Ok(());
            }
        }
        let unit = self
            .characters
            .get_mut(&char_id)
            .expect("validated carrier");
        let row = &season["charChessDataDict"][&unit.chess_id];
        if !data.is_legacy()
            && is_round_projection(season, &self.equipment[&equip_id].chess_id)
            && text_opt(row, "upgradeChessId").is_none()
        {
            return Err(RuleError::bad_request("卫戍协议博士投影的目标无法晋升"));
        }
        let capacity = number(row, "equipSlotNum")? as usize;
        if let Some(replaced) = replaced {
            let index = unit
                .equip_inst_ids
                .iter()
                .position(|id| *id == replaced)
                .or_bad_request("指定卫戍协议装备未佩戴")?;
            unit.equip_inst_ids[index] = equip_id;
            self.equipment.remove(&replaced);
        } else {
            RuleError::reject_if(
                unit.equip_inst_ids.len() >= capacity,
                "卫戍协议干员的装备栏已满",
            )?;
            unit.equip_inst_ids.push(equip_id);
        }
        self.positions.remove(&equip_id);
        if let Some(counters) = &mut self.title_counters {
            counters.equipment_uses = counters.equipment_uses.saturating_add(1);
        }
        Ok(())
    }

    pub(super) fn swap_local_owned_lineup(
        &mut self,
        context: &EffectContext<'_>,
        board: i32,
        reserve: i32,
    ) -> RuleResult {
        if !self.has_local_lineup_board() || self.token_positions.iter().any(|p| p.inst_id == board)
        {
            return Err(RuleError::bad_request(
                "lineup swap requires an ordinary field unit without active tokens",
            ));
        }
        let board_pos = self.positions.get(&board).copied().filter(|p| {
            p.chess_type == CHAR
                && self.board_cells.battlefield.contains(&p.position)
                && p.direction < 4
                && self.characters.contains_key(&board)
        });
        let reserve_pos = self.positions.get(&reserve).copied().filter(|p| {
            p.chess_type == CHAR
                && self.board_cells.character_bench.contains(&p.position)
                && self.characters.contains_key(&reserve)
        });
        let (Some(a), Some(b)) = (board_pos, reserve_pos) else {
            return Err(RuleError::bad_request("invalid owned lineup swap"));
        };
        let mut positions = self.token_positions.clone();
        positions.push(Position {
            inst_id: reserve,
            ..a
        });
        positions.push(Position {
            inst_id: board,
            ..b
        });
        let mut candidate = self.clone();
        candidate.apply_to_candidate(
            context,
            "changePosition",
            &json!({"positions": positions}),
        )?;
        if !self.positions.keys().eq(candidate.positions.keys()) {
            return Err(RuleError::bad_request(
                "lineup swap requires a complete native layout",
            ));
        }
        *self = candidate;
        Ok(())
    }

    fn has_local_lineup_board(&self) -> bool {
        let normal = BoardCells::single_normal();
        self.board_cells.battlefield == normal.battlefield
            && self.board_cells.character_bench == normal.character_bench
    }

    pub(super) fn local_lineup(
        &self,
        season: &Value,
        package: &dtnext_data::Package,
    ) -> Vec<Value> {
        if !self.has_local_lineup_board() {
            return Vec::new();
        }
        self.characters
            .values()
            .filter_map(|unit| {
                let position = self
                    .positions
                    .get(&unit.inst_id)
                    .filter(|p| p.chess_type == CHAR)?;
                let deployed = self.board_cells.battlefield.contains(&position.position);
                if deployed
                    && (position.direction >= 4
                        || self
                            .token_positions
                            .iter()
                            .any(|p| p.inst_id == unit.inst_id))
                {
                    return None;
                }
                (deployed
                    || self
                        .board_cells
                        .character_bench
                        .contains(&position.position))
                .then(|| {
                    let row = &season["charChessDataDict"][&unit.chess_id];
                    let name = row["charId"]
                        .as_str()
                        .and_then(|id| package.record("character_table", "Characters", id))
                        .and_then(|record| record.str("Name"))
                        .or_else(|| row["name"].as_str())
                        .unwrap_or(&unit.chess_id);
                    json!({"id":unit.inst_id,"label":name,"deployed":deployed})
                })
            })
            .collect()
    }

    fn change_positions(
        &mut self,
        shop: &Shop<'_>,
        args: &Value,
        native_local_layout: bool,
    ) -> RuleResult {
        let mut positions = Vec::<Position>::deserialize(&args["positions"])
            .map_err(|_| RuleError::bad_request("无效的卫戍协议棋子站位"))?;
        let legacy_season = shop.data.is_legacy();
        if !legacy_season && self.board_cells.battlefield == solo_boss_cells(SOLO_BOSS_FIRST_ROW) {
            // ReqMoveChess uses default-map coordinates for the boss board.
            for position in positions.iter_mut().filter(|position| {
                matches!(position.chess_type, CHAR | TOKEN) && position.position > 0
            }) {
                if let Some(cell) = position
                    .position
                    .checked_add(SOLO_BOSS_MOVE_OFFSET)
                    .filter(|cell| self.board_cells.battlefield.contains(cell))
                {
                    position.position = cell;
                }
            }
        }
        let protect_shared_cells = !native_local_layout;
        let legacy_limits = if legacy_season {
            let season = shop.season;
            let deployed =
                limit(season, "maxBattleChessCnt")?.max(usize::from(self.deployment_limit));
            let bench = limit(season, "maxDeckChessCnt")?;
            let equipment = if season.get("baseRewardDataList").is_some() {
                0
            } else {
                limit(season, "maxDeckEquipmentChessCnt")?
            };
            RuleError::reject_if(
                positions.len() > deployed + bench + equipment,
                "卫戍协议棋子站位个数超限",
            )?;
            Some((deployed, bench))
        } else {
            None
        };

        let mut updated = BTreeSet::new();
        let mut tokens = Vec::new();
        for position in positions {
            let id = position.inst_id;
            let cell = &position.position;
            let owned = match position.chess_type {
                CHAR | TOKEN => self.characters.contains_key(&id),
                EQUIP => self.equipment.contains_key(&id),
                _ => false,
            };
            RuleError::reject_if(!owned, "卫戍协议站位引用了无效实例")?;
            if position.chess_type == TOKEN && !legacy_season && *cell <= 0 {
                // The client regenerates reserve tokens; they are not placed pieces.
                continue;
            }
            if protect_shared_cells {
                let allowed = match position.chess_type {
                    CHAR => {
                        self.board_cells.character_bench.contains(cell)
                            || (self.board_cells.battlefield.contains(cell)
                                && (!legacy_season || position.direction < 4))
                    }
                    TOKEN => !legacy_season && self.board_cells.battlefield.contains(cell),
                    EQUIP => {
                        self.equipment_on_bench(id)
                            && self.board_cells.equipment_bench.contains(cell)
                    }
                    _ => false,
                };
                RuleError::reject_if(
                    !allowed || (position.chess_type != TOKEN && !updated.insert(id)),
                    "卫戍协议棋子或站位不可用",
                )?;
            }
            if position.chess_type == TOKEN {
                tokens.push(position);
            } else {
                self.positions.insert(id, position);
            }
        }
        // A deployed token follows its host: withdrawing the operator removes
        // its battlefield tokens, even when a position packet contains the
        // old token rows. Evaluate this after applying all host moves.
        tokens.retain(|token| {
            self.positions.get(&token.inst_id).is_some_and(|host| {
                host.chess_type == CHAR
                    && if native_local_layout {
                        host.position > 0
                    } else {
                        self.board_cells.battlefield.contains(&host.position)
                    }
            })
        });
        if protect_shared_cells {
            let mut cells = BTreeSet::new();
            if self.positions.values().chain(&tokens).any(|position| {
                let layer = if position.chess_type == TOKEN {
                    CHAR
                } else {
                    position.chess_type
                };
                !cells.insert((layer, position.position))
            }) {
                return Err(RuleError::bad_request("卫戍协议站位冲突"));
            }
        }
        if let Some((max_deployed, max_bench)) = legacy_limits {
            let deployed = self.deployed_character_count();
            if self.reserve_count(shop.season) > max_bench
                || deployed > max_deployed
                || i32::try_from(deployed).ok() != Some(argument(args, "deployCount")?)
            {
                return Err(RuleError::bad_request("卫戍协议部署数量不符或超限"));
            }
        }
        tokens.sort_unstable_by_key(|token| token.position);
        self.token_positions = tokens;
        Ok(())
    }
}

struct Shop<'a> {
    multi: bool,
    data: &'a AutoChessData,
    season: &'a Value,
    mode: &'a Value,
    levels: &'a Map<String, Value>,
    max_level: i32,
    squad: &'a Map<String, Value>,
}

impl<'a> Shop<'a> {
    fn for_effect(context: &EffectContext<'a>) -> RuleResult<Self> {
        Self::new(context.data, context.season, context.mode_id, context.squad)
    }

    fn new(
        data: &'a AutoChessData,
        season: &'a Value,
        mode_id: &str,
        squad: &'a Value,
    ) -> RuleResult<Self> {
        let levels = object(&season["shopLevelDataDict"][mode_id])?;
        let max_level = levels
            .keys()
            .filter_map(|id| id.parse().ok())
            .max()
            .or_internal("缺少卫戍协议商店等级")?;
        Ok(Self {
            multi: mode_id.starts_with("mode_multi_"),
            data,
            season,
            mode: &season["modeDataDict"][mode_id],
            levels,
            max_level,
            squad: object(squad)?,
        })
    }

    fn level(&self, level: i32) -> RuleResult<&Value> {
        self.levels
            .get(&level.to_string())
            .or_bad_request("卫戍协议商店等级不可用")
    }

    fn char_price(&self, id: &str) -> RuleResult<&Value> {
        let normal = normal_id(self.season, id);
        let tier = number(&self.season["charShopChessDatas"][normal], "chessLevel")?;
        price_by_tier(self.season, id, tier)
    }

    fn characters(&self, level: i32, exact: bool) -> RuleResult<Vec<ShopGood>> {
        let rows = object(&self.season["charShopChessDatas"])?;
        let mut pool = Vec::new();
        let mut slots: Vec<_> = self.squad.keys().collect();
        slots.sort_unstable();
        for id in slots {
            let shop_row = some_or!(rows.get(id), continue);
            let tier = number(shop_row, "chessLevel")?;
            if tier > level
                || (exact && tier != level)
                || shop_row["isHidden"].as_bool() == Some(true)
                || text_opt(&self.squad[id], "charId").is_none()
            {
                continue;
            }
            let row = &self.season["charChessDataDict"][id];
            if self.bonds_exclude(row) {
                continue;
            }
            let price = number(self.char_price(id)?, "purchasePrice")?;
            pool.push(offer(id, row, CHAR, price)?);
        }
        Ok(pool)
    }

    fn bonds_exclude(&self, row: &Value) -> bool {
        let bonds = some_or!(row["bondIds"].as_array(), return false);
        let disabled = some_or!(self.mode["inactiveBondIdList"].as_array(), return false);
        let core = bonds.iter().filter(|id| {
            id.as_str().is_some_and(|id| {
                self.data.shared["bondInfoDict"][id]["isPower"].as_bool() == Some(true)
            })
        });
        let mut core = core.peekable();
        if core.peek().is_some() {
            return core.all(|id| disabled.contains(id));
        }
        !bonds.is_empty() && bonds.iter().all(|id| disabled.contains(id))
    }

    fn equipment(&self, level: i32) -> RuleResult<Vec<ShopGood>> {
        equipment_candidates(self.season, level)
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

fn equipment_candidates(season: &Value, level: i32) -> RuleResult<Vec<ShopGood>> {
    let rows = object(&season["trapShopChessDatas"])?;
    let mut slots: Vec<_> = rows.keys().collect();
    slots.sort_unstable();
    let mut pool = Vec::new();
    for id in slots {
        let shop_row = &rows[id];
        if number(shop_row, "itemLevel")? > level || shop_row["hideInShop"].as_bool() == Some(true)
        {
            continue;
        }
        let row = &season["trapChessDataDict"][id];
        let price = number(row, "purchasePrice")?;
        pool.push(offer(id, row, EQUIP, price)?);
    }
    Ok(pool)
}

fn offer(id: &str, row: &Value, chess_type: u8, price: i32) -> RuleResult<ShopGood> {
    Ok(ShopGood {
        slot_id: 0,
        chess_id: id.to_string(),
        chess_identifier: number(row, "identifier")?,
        chess_type,
        price,
        is_frozen: false,
    })
}

pub(super) fn normal_id<'a>(season: &'a Value, id: &'a str) -> &'a str {
    season["chessNormalIdLookupDict"][id].as_str().unwrap_or(id)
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
