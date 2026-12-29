use crate::multiplayer::autochess::chess_pool;
use super::super::*;

impl Economy {
    fn editor_offers(&self, context: &EffectContext<'_>) -> RuleResult<Vec<ShopGood>> {
        let mut offers = self.recruit_candidates(context, self.shop_level, RecruitSource::Exchange)?;
        let mut equipment = equipment_candidates(context.season, self.shop_level)?;
        if let Some(mut stock) = self.equipment_stock() {
            for good in self.goods.values().filter(|good| good.chess_type == EQUIP) {
                stock.include(&good.chess_id);
            }
            equipment.retain(|good| stock.weight(context.season, &good.chess_id) > 0);
        }
        offers.extend(equipment);
        Ok(offers)
    }

    pub(crate) fn editor_shop(
        &self,
        context: &EffectContext<'_>,
        package: &dtnext_data::Package,
    ) -> RuleResult<Value> {
        let shop = Shop::for_effect(context)?;
        let (chars, total) = slot_counts(shop.level(self.shop_level)?)?;
        let season = context.season;
        let name = |good: &ShopGood| {
            let id = &good.chess_id;
            let row = if good.chess_type == CHAR {
                &season["charChessDataDict"][id]
            } else {
                &season["trapChessDataDict"][id]
            };
            let member = &context.squad[normal_id(season, id)];
            text_opt(member, "charId")
                .or_else(|| text_opt(row, "charId"))
                .and_then(|char_id| chess_pool::definition(package, char_id, member["tmplId"].str_or_empty()))
                .and_then(|record| record.str("Name"))
                .or_else(|| text_opt(row, "name"))
                .unwrap_or(id)
                .to_owned()
        };
        let slots: Vec<_> = (0..total)
            .map(|slot| {
                let good = self.goods.get(&slot);
                json!({
                    "slotId":slot,
                    "chessType":slot_type(good, slot, chars),
                    "chessId":good.map_or("", |good| good.chess_id.as_str()),
                    "name":good.map(name).unwrap_or_default(),
                    "price":good.map_or(0, |good| good.price),
                    "isFrozen":good.is_some_and(|good| good.is_frozen),
                })
            })
            .collect();
        let mut catalog = Vec::new();
        for good in self.editor_offers(context)? {
            let tier = if good.chess_type == CHAR {
                number(&season["charShopChessDatas"][&good.chess_id], "chessLevel")?
            } else {
                number(&season["trapShopChessDatas"][&good.chess_id], "itemLevel")?
            };
            catalog.push((good.chess_type, tier, name(&good), good.chess_id, good.price));
        }
        catalog.sort_unstable();
        let catalog: Vec<_> = catalog.into_iter().map(|(kind, tier, name, id, price)| {
            json!({"chessType":kind, "chessId":id, "name":name, "price":price, "tier":tier})
        }).collect();
        Ok(json!({
            "level":self.shop_level, "maxLevel":shop.max_level,
            "freeRefreshCnt":self.free_refresh_cnt, "maxFreeRefreshCnt":i8::MAX,
            "upgradePrice":self.upgrade_price, "refreshPrice":self.refresh_price,
            "frozen":!self.goods.is_empty() && self.goods.values().all(|good| good.is_frozen),
            "locked":!self.special_goods.is_empty(),
            "slots":slots, "catalog":catalog,
        }))
    }

    pub(crate) fn edit_shop(&mut self, context: &EffectContext<'_>, action: &Value) -> RuleResult {
        self.check_regular_shop()?;
        let shop = Shop::for_effect(context)?;
        let op = action["op"].str_or_empty();
        match op {
            "level" => {
                let level = argument(action, "value")?;
                if self.shop_level != level {
                    let target = shop.level(level)?;
                    let old_chars = number(shop.level(self.shop_level)?, "charChessCount")?;
                    let (chars, total) = slot_counts(target)?;
                    self.upgrade_price = number(target, "initialUpgradePrice")?;
                    self.reindex_shop_offers(old_chars, chars, total - chars);
                    self.shop_level = level;
                }
            }
            "freeRefreshCnt" => {
                let count = argument(action, "value")?;
                RuleError::reject_if(!(0..=i32::from(i8::MAX)).contains(&count), "卫戍协议免费刷新次数超限")?;
                self.free_refresh_cnt = count;
                self.preferential_refreshes.truncate(count as usize);
            }
            "frozen" => {
                let frozen = flag(action, "value")?;
                for good in self.goods.values_mut() {
                    good.is_frozen = frozen;
                }
            }
            "refresh" => {
                // 编辑补货不消耗免费或定向刷新，也不累计手动刷新次数。
                self.goods.clear();
                self.restock(&shop, false, &[])?;
            }
            "replace" | "clear" => {
                let slot = argument(action, "slotId")?;
                let (chars, total) = slot_counts(shop.level(self.shop_level)?)?;
                RuleError::reject_if(!(0..total).contains(&slot), "卫戍协议商店槽位无效")?;
                if op == "clear" {
                    self.goods.remove(&slot);
                    return Ok(());
                }
                let id = text_opt(action, "chessId").or_bad_request("请选择卫戍协议商品")?;
                let previous = self.goods.get(&slot);
                if previous.is_some_and(|good| good.chess_id == id) {
                    return Ok(());
                }
                let kind = slot_type(previous, slot, chars);
                let mut good = self
                    .editor_offers(context)?
                    .into_iter()
                    .find(|good| good.chess_type == kind && good.chess_id == id)
                    .or_bad_request("卫戍协议商品不可用或库存不足")?;
                good.slot_id = slot;
                good.is_frozen = previous.is_some_and(|good| good.is_frozen);
                self.goods.insert(slot, good);
            }
            _ => return Err(RuleError::bad_request("未知的卫戍协议商店编辑操作")),
        }
        Ok(())
    }
}

fn slot_counts(level: &Value) -> RuleResult<(i32, i32)> {
    let chars = number(level, "charChessCount")?;
    let items = number(level, "itemCount")?;
    let total = chars
        .checked_add(items)
        .filter(|total| *total <= i32::from(u8::MAX))
        .or_internal("无效的卫戍协议商店槽位数")?;
    Ok((chars, total))
}

fn slot_type(good: Option<&ShopGood>, slot: i32, chars: i32) -> u8 {
    // 奇迹刷新能在装备位放置干员，已有商品以实际类型为准。
    good.map_or(if slot < chars { CHAR } else { EQUIP }, |good| good.chess_type)
}
