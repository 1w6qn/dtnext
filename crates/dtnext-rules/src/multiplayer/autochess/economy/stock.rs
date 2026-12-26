use super::*;

// 规程内容表只给阶次。各阶单人份数采用 2026-11-24 黑蓑影卫攻略组的刷新统计。
const CHARACTER_COPIES: [usize; 6] = [12, 14, 18, 16, 8, 5];

pub(super) struct CharacterStock<'a> {
    season: &'a Value,
    used: BTreeMap<String, usize>,
    multi: bool,
    pub(super) legacy: bool,
}

impl CharacterStock<'_> {
    pub(super) fn remaining(&self, id: &str) -> usize {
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

    pub(super) fn display(&mut self, id: &str) {
        *self.used.entry(id.to_owned()).or_default() += 1;
    }

    pub(super) fn draw<'a>(
        &self,
        economy: &mut Economy,
        pool: &'a [ShopGood],
    ) -> Option<&'a ShopGood> {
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

impl Economy {
    pub(in super::super) fn set_other_character_copies(&mut self, counts: BTreeMap<String, usize>) {
        self.other_character_copies = counts;
    }

    pub(in super::super) fn count_characters(
        &self,
        season: &Value,
        counts: &mut BTreeMap<String, usize>,
    ) {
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

    pub(super) fn character_stock<'a>(&self, shop: &Shop<'a>) -> CharacterStock<'a> {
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

    pub(in super::super) fn recruit_candidates(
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

    pub(in super::super) fn set_equipment_stock(&mut self, used: EquipmentStock) {
        self.equipment_stock_base = Some(used);
    }

    pub(in super::super) fn count_equipment(&self, used: &mut EquipmentStock) {
        for item in self.equipment.values() {
            used.include(&item.chess_id);
        }
    }

    pub(in super::super) fn reserve_equipment_reward(&mut self, chess_id: &str) {
        if let Some(used) = &mut self.equipment_stock_base {
            used.include(chess_id);
        }
    }

    pub(in super::super) fn release_equipment_reward(&mut self, chess_id: &str) {
        if let Some(used) = &mut self.equipment_stock_base {
            used.release(chess_id);
        }
    }

    pub(in super::super) fn equipment_stock(&self) -> Option<EquipmentStock> {
        let mut used = self.equipment_stock_base.clone()?;
        self.count_equipment(&mut used);
        Some(used)
    }

    pub(in super::super) fn equipment_available(&self, season: &Value, chess_id: &str) -> bool {
        self.equipment_stock()
            .is_none_or(|used| used.weight(season, chess_id) > 0)
    }

    pub(in super::super) fn sample_equipment<'a>(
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

    pub(in super::super) fn reward_candidates(
        &self,
        context: &EffectContext<'_>,
        tier: i32,
    ) -> RuleResult<Vec<ShopGood>> {
        self.recruit_candidates(context, tier, RecruitSource::Reward)
    }

    pub(in super::super) fn draw_reward_character(
        &mut self,
        context: &EffectContext<'_>,
        pool: &[ShopGood],
    ) -> RuleResult<Option<String>> {
        let shop = Shop::for_effect(context)?;
        let stock = self.character_stock(&shop);
        Ok(stock.draw(self, pool).map(|good| good.chess_id.clone()))
    }

    pub(in super::super) fn draw_reward_equipment(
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

    pub(in super::super) fn draw_equipment_up_to(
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
}
