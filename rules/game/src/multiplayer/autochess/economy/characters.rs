use super::*;

impl Economy {
    pub(in super::super) fn sacrifice_character(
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

    pub(in super::super) fn promote_character(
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

    pub(super) fn resolve_round_projections(&mut self, shop: &Shop<'_>) -> RuleResult {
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

    pub(in super::super) fn transform_character_for_skill(
        &mut self,
        context: &EffectContext<'_>,
        inst_id: i32,
        chess_id: &str,
    ) -> RuleResult {
        let shop = Shop::for_effect(context)?;
        self.change_character_identity(&shop, inst_id, chess_id)?;
        self.refresh_bonds(shop.data, shop.season, shop.mode)
    }

    pub(in super::super) fn remove_and_grant_for_skill(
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

    pub(super) fn change_character_identity(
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
        unit.squad_id = promoted_slot(shop.season, chess_id);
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

    pub(in super::super) fn copy_character_for_skill(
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

    pub(super) fn finish_acquisition(&mut self, shop: &Shop<'_>) -> RuleResult {
        self.fill_bench();
        self.refresh_bonds(shop.data, shop.season, shop.mode)
    }

    pub(in super::super) fn try_grant_character(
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

    pub(in super::super) fn grant_character(
        &mut self,
        context: &EffectContext<'_>,
        chess_id: &str,
    ) -> RuleResult {
        RuleError::reject_if(
            !self.try_grant_character(context, chess_id)?,
            CHARACTER_RESERVE_FULL,
        )
    }

    pub(super) fn try_acquire_character(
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
            squad_id: promoted_slot(shop.season, chess_id),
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

    pub(super) fn reward_promotion(&mut self, shop: &Shop<'_>) -> RuleResult {
        self.open_promotion_shop(shop)?;

        let extra = self
            .promotion_bonus
            .as_mut()
            .and_then(RoundPromotionBonus::advance)
            .unwrap_or_default();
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
}
