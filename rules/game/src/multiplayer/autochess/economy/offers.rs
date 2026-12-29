use super::*;

impl Economy {
    pub(super) fn refresh_shop(&mut self, shop: &Shop<'_>) -> RuleResult {
        self.check_regular_shop()?;
        if self.free_refresh_cnt > 0 {
            self.free_refresh_cnt -= 1;
        } else {
            self.spend(self.refresh_price)?;
        }
        if !shop.data.is_legacy() {
            // 手动刷新解除冻结，自动和技能补货仍须保留冻结栏位。
            self.goods.clear();
        }

        self.restock(shop, true, &[])
    }

    pub(super) fn upgrade_shop(&mut self, shop: &Shop<'_>) -> RuleResult {
        self.check_regular_shop()?;
        let level = self.shop_level + 1;
        let target = shop.level(level)?;
        let price = number(target, "initialUpgradePrice")?;
        self.spend(self.upgrade_price)?;
        if !shop.data.is_legacy() {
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

        Ok(())
    }

    pub(super) fn reindex_shop_offers(&mut self, old_chars: i32, new_chars: i32, new_items: i32) {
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

    pub(super) fn buy(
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

    pub(in super::super) fn enqueue_special_goods(&mut self, offers: BTreeMap<i32, ShopGood>) {
        self.enqueue_special_choices(offers, 1);
    }

    pub(in super::super) fn enqueue_special_choices(
        &mut self,
        offers: BTreeMap<i32, ShopGood>,
        choices: u8,
    ) {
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

    pub(in super::super) fn grant_free_refreshes(&mut self, count: i32) -> RuleResult {
        self.free_refresh_cnt = self
            .free_refresh_cnt
            .checked_add(count)
            .filter(|total| *total <= i32::from(i8::MAX))
            .or_internal("卫戍协议免费刷新数量超限")?;
        Ok(())
    }

    pub(in super::super) fn grant_preferential_refresh(
        &mut self,
        mode: &Value,
        bond: &str,
    ) -> RuleResult {
        self.grant_free_refreshes(1)?;
        if self.recruitment_bond_available(mode, bond) {
            self.preferential_refreshes.push_back(bond.to_owned());
        }
        Ok(())
    }

    pub(in super::super) fn swap_sold_character(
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

    pub(in super::super) fn grant_bond_refresh(&mut self, bond_id: &str, count: i32) -> RuleResult {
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

    // 商店和指令在 EffectState 的候选态上执行，内部动作失败直接向外传播。
    pub(in super::super) fn refresh_for_skill(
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

    pub(in super::super) fn refresh_for_equipment_bond(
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

    pub(in super::super) fn special_equipment_offers(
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

    pub(in super::super) fn refresh_equipment_for_skill(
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
}
