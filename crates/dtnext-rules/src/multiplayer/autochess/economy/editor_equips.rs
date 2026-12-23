use super::super::effects::EffectState;
use super::*;

impl Economy {
    pub(crate) fn editor_equips(&self, season: &Value, package: &dtnext_data::Package) -> Value {
        let rows = &season["trapChessDataDict"];
        let describe = |id: &str| {
            let row = &rows[id];
            let shop = &season["trapShopChessDatas"][normal_id(season, id)];
            let name = text_opt(row, "charId")
                .or_else(|| text_opt(shop, "trapId"))
                .and_then(|trap| package.record("character_table", "Characters", trap))
                .and_then(|record| record.str("Name"))
                .or_else(|| text_opt(row, "name"))
                .unwrap_or(id);
            let golden = row["isGolden"] == true;
            json!({
                "chessId": id,
                "name": if golden { format!("金·{name}") } else { name.to_owned() },
                "level": shop["itemLevel"],
                "isGolden": golden,
                "canUpgrade": text_opt(row, "upgradeChessId").is_some(),
            })
        };
        let mut catalog: Vec<_> = rows
            .object_entries()
            .filter(|(_, row)| row["identifier"].is_number())
            .map(|(id, _)| describe(id))
            .collect();
        catalog.sort_unstable_by(|a, b| {
            a["level"]
                .as_u64()
                .cmp(&b["level"].as_u64())
                .then_with(|| a["chessId"].as_str().cmp(&b["chessId"].as_str()))
        });
        let owned: Vec<_> = self
            .equipment
            .values()
            .map(|item| {
                let id = item.inst_id;
                let carrier = self.characters.values().find(|unit| unit.equip_inst_ids.contains(&id));
                let mut info = describe(&item.chess_id);
                info["instId"] = json!(id);
                info["charInstId"] = json!(carrier.map(|unit| unit.inst_id));
                info["position"] = json!(self.positions.get(&id).map(|pos| pos.position));
                info
            })
            .collect();
        json!({ "catalog": catalog, "owned": owned })
    }

    pub(crate) fn edit_equip(
        &mut self,
        context: &EffectContext<'_>,
        effects: &mut EffectState,
        action: &Value,
    ) -> RuleResult {
        let season = context.season;
        let rows = &season["trapChessDataDict"];
        match action["op"].str_or_empty() {
            "add" => {
                let id = text_opt(action, "chessId")
                    .filter(|id| rows[*id]["identifier"].is_number())
                    .or_bad_request("卫戍协议装备不存在")?;
                RuleError::reject_if(self.equipment_reserve_full(season)?, EQUIPMENT_RESERVE_FULL)?;
                let inst_id = self.allocate_id()?;
                self.equipment.insert(
                    inst_id,
                    Equipment {
                        inst_id,
                        chess_id: id.to_owned(),
                        chess_identifier: number(&rows[id], "identifier")?,
                        coin_jar_rounds: 0,
                    },
                );
                self.fill_bench();
                RuleError::reject_if(!self.equipment_on_bench(inst_id), EQUIPMENT_RESERVE_FULL)?;
            }
            "remove" => {
                let id = argument(action, "instId")?;
                RuleError::reject_if(!self.equipment.contains_key(&id), "卫戍协议装备实例不存在")?;
                self.remove_equipment(id);
                self.fill_bench();
            }
            "equip" => {
                let args = json!({
                    "equipChessInstId": argument(action, "instId")?,
                    "charChessInstId": argument(action, "charInstId")?,
                    "isChangeEquip": false,
                });
                effects.operate_economy(context, self, "useEquip", &args)?;
                return Ok(());
            }
            "unequip" => {
                let id = argument(action, "instId")?;
                RuleError::reject_if(self.equipment_reserve_full(season)?, EQUIPMENT_RESERVE_FULL)?;
                let unit = self
                    .characters
                    .values_mut()
                    .find(|unit| unit.equip_inst_ids.contains(&id))
                    .or_bad_request("指定卫戍协议装备未佩戴")?;
                unit.equip_inst_ids.retain(|inst| *inst != id);
                self.fill_bench();
                RuleError::reject_if(!self.equipment_on_bench(id), EQUIPMENT_RESERVE_FULL)?;
            }
            "upgrade" => {
                let id = argument(action, "instId")?;
                let item = self.equipment.get_mut(&id).or_bad_request("卫戍协议装备实例不存在")?;
                let upgrade = text_opt(&rows[&item.chess_id], "upgradeChessId")
                    .or_bad_request("该卫戍协议装备无法升级")?;
                item.chess_identifier = number(&rows[upgrade], "identifier")?;
                item.chess_id = upgrade.to_owned();
                item.coin_jar_rounds = 0;
            }
            _ => return Err(RuleError::bad_request("无效的卫戍协议装备编辑操作")),
        }
        self.refresh_bonds(context.data, season, context.mode())
    }
}
