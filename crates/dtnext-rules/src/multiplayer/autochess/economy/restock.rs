use super::*;

impl Economy {
    pub(super) fn restock(
        &mut self,
        shop: &Shop<'_>,
        manual: bool,
        preferred: &[ShopGood],
    ) -> RuleResult {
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

        let (guaranteed, guaranteed_slots) =
            self.guaranteed_offers(shop, &stock, &characters, char_vacancies, manual);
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

        let pool = RefreshPool {
            characters,
            equipment,
            char_vacancies,
            preferred,
            guaranteed,
            guaranteed_slots,
            miracle_slot,
            same_tier,
        };
        let mut restocked = false;
        for (index, slot) in vacancies.into_iter().enumerate() {
            if let Some(mut offer) = pool.draw(self, &mut stock, shop.season, index, slot) {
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

    fn guaranteed_offers(
        &mut self,
        shop: &Shop<'_>,
        stock: &CharacterStock<'_>,
        characters: &[ShopGood],
        char_vacancies: usize,
        manual: bool,
    ) -> (Vec<ShopGood>, usize) {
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

        (guaranteed, guaranteed_slots)
    }
}

struct RefreshPool<'a> {
    characters: Vec<ShopGood>,
    equipment: Vec<ShopGood>,
    char_vacancies: usize,
    preferred: &'a [ShopGood],
    guaranteed: Vec<ShopGood>,
    guaranteed_slots: usize,
    miracle_slot: Option<i32>,
    same_tier: Vec<ShopGood>,
}

impl RefreshPool<'_> {
    fn draw(
        &self,
        economy: &mut Economy,
        stock: &mut CharacterStock<'_>,
        season: &Value,
        index: usize,
        slot: i32,
    ) -> Option<ShopGood> {
        let miracle_draw = |economy: &mut Economy| {
            (Some(slot) == self.miracle_slot)
                .then(|| stock.draw(economy, &self.same_tier))
                .flatten()
        };
        let offer = if index < self.char_vacancies {
            let preferred = self
                .preferred
                .get(index)
                .filter(|good| stock.remaining(&good.chess_id) > 0);
            let good = preferred
                .or_else(|| {
                    if index < self.guaranteed_slots {
                        stock.draw(economy, &self.guaranteed)
                    } else {
                        None
                    }
                })
                .or_else(|| miracle_draw(economy))
                .or_else(|| stock.draw(economy, &self.characters));
            if let Some(good) = good {
                stock.display(&good.chess_id);
            }
            good
        } else {
            miracle_draw(economy).or_else(|| {
                economy
                    .sample_equipment(
                        season,
                        self.equipment.iter().map(|good| good.chess_id.as_str()),
                        true,
                    )
                    .map(|i| &self.equipment[i])
            })
        };

        offer.cloned()
    }
}
