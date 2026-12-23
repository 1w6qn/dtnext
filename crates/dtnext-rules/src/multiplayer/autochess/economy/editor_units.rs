use super::super::chess_pool;
use super::*;

fn editor_tier(season: &Value, squad: &Value, id: &str) -> Option<i64> {
    let row = &season["charShopChessDatas"][id];
    text_opt(&squad[id], "charId")?;
    if row["isHidden"] == true || normal_id(season, id) != id {
        return None;
    }
    row["chessLevel"].as_i64()
}

impl Economy {
    pub(in crate::multiplayer::autochess) fn editor_units(
        &self,
        season: &Value,
        package: &dtnext_data::Package,
        squad: &Value,
    ) -> Value {
        let label = |id: &str| {
            let slot = &squad[normal_id(season, id)];
            let name = text_opt(slot, "charId")
                .and_then(|character| chess_pool::definition(package, character, slot["tmplId"].str_or_empty()))
                .and_then(|record| record.str("Name"));
            name.or_else(|| text_opt(&season["charChessDataDict"][id], "name")).unwrap_or(id).to_owned()
        };
        let mut catalog: Vec<_> = squad
            .object_entries()
            .filter_map(|(id, _)| Some((editor_tier(season, squad, id)?, label(id), id)))
            .collect();
        catalog.sort_unstable();
        let catalog: Vec<_> = catalog
            .into_iter()
            .map(|(tier, name, id)| json!({"chessId":id, "label":name, "tier":tier}))
            .collect();
        let owned: Vec<_> = self
            .characters
            .values()
            .map(|unit| {
                let id = unit.inst_id;
                let row = &season["charChessDataDict"][&unit.chess_id];
                let pos = self.positions.get(&id);
                json!({
                    "id":id, "chessId":unit.chess_id, "label":label(&unit.chess_id),
                    "elite":row["isGolden"] == true, "canPromote":text_opt(row, "upgradeChessId").is_some(),
                    "positioned":pos.is_some(), "deployed":self.is_deployed(id),
                    "position":pos.map(|p| p.position), "direction":pos.map(|p| p.direction),
                })
            })
            .collect();
        json!({
            "available":self.has_local_lineup_board(), "catalog":catalog, "owned":owned,
            "battlefield":self.board_cells.battlefield,
            "bench":self.board_cells.character_bench.iter().rev().collect::<Vec<_>>(),
        })
    }

    pub(in crate::multiplayer::autochess) fn edit_unit(
        &mut self,
        context: &EffectContext<'_>,
        action: &Value,
    ) -> RuleResult {
        RuleError::reject_if(!self.has_local_lineup_board(), "仅普通棋盘支持编辑干员")?;
        let shop = Shop::for_effect(context)?;
        let season = shop.season;
        let op = action["op"].str_or_empty();
        match op {
            "add" => {
                let chess_id = text_opt(action, "chessId")
                    .filter(|id| editor_tier(season, context.squad, id).is_some())
                    .or_bad_request("卫戍协议干员不在本局可选棋池")?;
                // 直接编辑持有棋子，避免招募合成、临时调度和称号进度。
                let inst_id = self.allocate_id()?;
                self.characters.insert(
                    inst_id,
                    Character {
                        inst_id,
                        chess_id: chess_id.to_owned(),
                        chess_identifier: number(&season["charChessDataDict"][chess_id], "identifier")?,
                        equip_inst_ids: Vec::new(),
                        sold_price: number(shop.char_price(chess_id)?, "chessSoldPrice")?,
                    },
                );
            }
            "remove" => {
                let id = argument(action, "id")?;
                self.characters.remove(&id).or_bad_request("卫戍协议干员实例不存在")?;
                self.positions.remove(&id);
            }
            "promote" | "demote" => {
                let id = argument(action, "id")?;
                let unit = self.characters.get_mut(&id).or_bad_request("卫戍协议干员实例不存在")?;
                let row = &season["charChessDataDict"][&unit.chess_id];
                let target = if op == "promote" {
                    let upgrade = text_opt(row, "upgradeChessId").or_bad_request("卫戍协议干员无法晋升")?;
                    unit.equip_inst_ids.clear();
                    upgrade
                } else {
                    let normal = normal_id(season, &unit.chess_id);
                    RuleError::reject_if(normal == unit.chess_id, "卫戍协议干员无法降阶")?;
                    let capacity = number(&season["charChessDataDict"][normal], "equipSlotNum")?;
                    unit.equip_inst_ids.truncate(capacity as usize);
                    normal
                }
                .to_owned();
                self.change_character_identity(&shop, id, &target)?;
            }
            "move" => self.edit_unit_position(&shop, action)?,
            _ => return Err(RuleError::bad_request("未知的卫戍协议干员编辑操作")),
        }
        self.finish_acquisition(&shop)?;
        RuleError::reject_if(
            self.reserve_count(season) > limit(season, "maxDeckChessCnt")?
                || self.characters.keys().any(|id| !self.positions.contains_key(id)),
            CHARACTER_RESERVE_FULL,
        )?;
        let equipped = self.equipped_ids();
        RuleError::reject_if(
            self.equipment.keys().any(|id| !equipped.contains(id) && !self.positions.contains_key(id))
                || (season.get("baseRewardDataList").is_none()
                    && self.equipment.len() - equipped.len() > limit(season, "maxDeckEquipmentChessCnt")?),
            EQUIPMENT_RESERVE_FULL,
        )
    }

    fn edit_unit_position(&mut self, shop: &Shop<'_>, action: &Value) -> RuleResult {
        let id = argument(action, "id")?;
        let position = argument(action, "position")?;
        let direction = argument(action, "direction")?;
        RuleError::reject_if(!(0..4).contains(&direction), "卫戍协议干员朝向无效")?;
        let current =
            self.positions.get(&id).filter(|p| p.chess_type == CHAR).or_bad_request("卫戍协议干员没有站位")?;
        let mut positions = self.token_positions.clone();
        positions.push(Position { position, direction: direction as u8, ..*current });
        if position != current.position {
            if let Some(other) =
                self.positions.values().find(|p| p.chess_type == CHAR && p.position == position)
            {
                positions.push(Position { inst_id: other.inst_id, ..*current });
            }
            RuleError::reject_if(
                positions
                    .iter()
                    .filter(|p| p.chess_type == CHAR)
                    .any(|p| self.token_positions.iter().any(|token| token.inst_id == p.inst_id)),
                "请先撤回干员的召唤物再移动",
            )?;
        }
        self.change_positions(shop, &json!({"positions":positions}), false)?;
        RuleError::reject_if(self.deployment_count() > self.max_deployment(shop.season), "卫戍协议部署数量超限")
    }
}
