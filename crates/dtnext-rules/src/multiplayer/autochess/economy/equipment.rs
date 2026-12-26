use super::*;

impl Economy {
    pub(in super::super) fn receive_selected_equipment(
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

    pub(in super::super) fn try_receive_equipment(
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

    pub(super) fn equipment_reserve_full(&self, season: &Value) -> RuleResult<bool> {
        Ok(if season.get("baseRewardDataList").is_some() {
            self.reserve_count(season) >= limit(season, "maxDeckChessCnt")?
        } else {
            self.equipment.len() - self.equipped_count()
                >= limit(season, "maxDeckEquipmentChessCnt")?
        })
    }

    pub(super) fn try_acquire_equipment(
        &mut self,
        season: &Value,
        chess_id: &str,
    ) -> RuleResult<bool> {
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

    pub(super) fn receive_equipment(&mut self, equipment: Equipment) {
        self.equipment.insert(equipment.inst_id, equipment);
        if let Some(counters) = &mut self.title_counters {
            counters.equipment_obtained = counters.equipment_obtained.saturating_add(1);
        }
    }

    pub(super) fn reward_equipment_promotion(&mut self, season: &Value) -> RuleResult {
        let Some(count) = self
            .equipment_promotion_bonus
            .as_mut()
            .and_then(RoundPromotionBonus::advance)
        else {
            return Ok(());
        };
        let offers =
            self.special_equipment_offers(season, self.shop_level.saturating_add(1), count)?;
        self.enqueue_special_goods(offers);
        Ok(())
    }

    pub(super) fn equipped_count(&self) -> usize {
        self.characters
            .values()
            .map(|unit| unit.equip_inst_ids.len())
            .sum()
    }

    pub(super) fn equipped_ids(&self) -> BTreeSet<i32> {
        self.characters
            .values()
            .flat_map(|unit| unit.equip_inst_ids.iter().copied())
            .collect()
    }

    pub(in super::super) fn discard_overflow_equipment(&mut self) {
        self.fill_bench();
        let equipped = self.equipped_ids();
        self.equipment
            .retain(|id, _| self.positions.contains_key(id) || equipped.contains(id));
    }

    pub(super) fn remove_equipment(&mut self, inst_id: i32) {
        self.equipment.remove(&inst_id);
        self.positions.remove(&inst_id);
        for unit in self.characters.values_mut() {
            let equipped_before = unit.equip_inst_ids.len();
            unit.equip_inst_ids.retain(|id| *id != inst_id);
            self.equipment_bonds_dirty |= equipped_before != unit.equip_inst_ids.len();
        }
    }

    pub(in super::super) fn equipment_on_bench(&self, id: i32) -> bool {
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

    pub(super) fn use_equip(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        args: &Value,
    ) -> RuleResult {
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

            let index = unit
                .equip_inst_ids
                .iter()
                .position(|id| *id == replaced)
                .or_bad_request("指定卫戍协议装备未佩戴")?;
            Some((index, replaced))
        } else {
            None
        };
        let items = &season["trapChessDataDict"];

        let fusion = if data.is_legacy() {
            None
        } else {
            self.fusion_partner(items, unit, equip_id, replaced.map(|(_, id)| id))
        };
        if let Some((mate_id, result)) = fusion {
            self.fuse_equipment(items, char_id, equip_id, mate_id, result)?;
        } else {
            self.equip_unit(data, season, char_id, equip_id, replaced)?;
        }
        if let Some(counters) = &mut self.title_counters {
            counters.equipment_uses = counters.equipment_uses.saturating_add(1);
        }
        Ok(())
    }

    fn fusion_partner<'a>(
        &self,
        items: &'a Value,
        unit: &Character,
        equip_id: i32,
        replaced: Option<i32>,
    ) -> Option<(i32, &'a str)> {
        let incoming = &self.equipment[&equip_id].chess_id;
        let incoming_row = &items[incoming];

        if incoming_row["canFuse"] != true {
            return None;
        }
        let mate = incoming_row["fuseWith"].as_str()?;
        let result = incoming_row["fuseResult"].as_str()?;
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
    }

    fn fuse_equipment(
        &mut self,
        items: &Value,
        char_id: i32,
        equip_id: i32,
        mate_id: i32,
        result: &str,
    ) -> RuleResult {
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

        Ok(())
    }

    fn equip_unit(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        char_id: i32,
        equip_id: i32,
        replaced: Option<(usize, i32)>,
    ) -> RuleResult {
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

        if let Some((index, replaced)) = replaced {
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

        Ok(())
    }
}
