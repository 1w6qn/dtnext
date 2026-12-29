use super::super::{data, effects};
use super::*;

impl IntrinsicBonds {
    pub(in super::super) fn ids<'a>(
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

    pub(in super::super) fn has_bond(&self, season: &Value, chess_id: &str, bond: &str) -> bool {
        self.ids(season, chess_id).any(|id| id == bond)
    }
}

impl Economy {
    pub(in super::super) fn active_bonds(&self) -> impl Iterator<Item = (&str, i64)> {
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

    pub(in super::super) fn record_bond_peaks(&mut self) {
        for (id, bond) in &self.bonds {
            if bond.is_active {
                let layers = i64::from(bond.stack_persist_cnt) + i64::from(bond.stack_tmp_cnt);
                let peak = self.bond_peaks.entry(id.clone()).or_default();
                *peak = (*peak).max(layers);
            }
        }
    }

    pub(in super::super) fn recruitment_bond_available(&self, mode: &Value, id: &str) -> bool {
        !self.opening_bans.contains(id) && Self::mode_effect_available(mode, id)
    }

    fn mode_effect_available(mode: &Value, id: &str) -> bool {
        !mode["inactiveBondIdList"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(id)))
    }

    fn opening_bans_only_restrict_pool(data: &AutoChessData, season: &Value) -> bool {
        // 规程开局禁选只限制卡池，已获得的单位仍可激活盟约。
        [data::VERSION_ID, data::REGULATION_EXPANSION_ID]
            .into_iter()
            .any(|version| {
                data.season(data::ACTIVITY_ID, version)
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

    pub(in super::super) fn layer_grant_bond_available(
        &self,
        data: &AutoChessData,
        season: &Value,
        mode: &Value,
        id: &str,
    ) -> bool {
        self.board_bond_available(data, season, mode, id)
    }

    pub(in super::super) fn grant_bond_layers(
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

    pub(in super::super) fn character_bond_ids<'a>(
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

    pub(in super::super) fn matching_bond_characters(
        &self,
        data: &AutoChessData,
        season: &Value,
        mode: &Value,
        ids: &[String],
    ) -> i32 {
        let conditions: Vec<_> = ids.iter()
            .filter(|id| self.board_bond_available(data, season, mode, id))
            .map(|id| (id.as_str(), BondCondition::read(data, &season["bondInfoDict"][id])))
            .collect();
        self.characters.values()
            .filter(|unit| {
                let bonds = self.character_bond_ids(season, unit);
                conditions.iter().any(|&(id, ref condition)| {
                    condition.includes(self, season, unit, bonds.contains(id))
                })
            })
            .map(|unit| normal_id(season, &unit.chess_id))
            .collect::<BTreeSet<_>>()
            .len() as i32
    }

    pub(in super::super) fn refresh_item_bonds(
        &mut self,
        context: &EffectContext<'_>,
    ) -> RuleResult {
        if self.equipment_bonds_dirty {
            self.refresh_bonds(context.data, context.season, context.mode())?;
        }
        Ok(())
    }

    pub(in super::super) fn refresh_bonds(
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

            let condition = BondCondition::read(data, record);
            let count = condition.count(self, season, &memberships, id);
            if let Some(status) = condition.status(record, self.bonds.get(id), count)? {
                bonds.insert(id.clone(), status);
            }
        }
        // 调和是盟约激活加成，独立于佩戴者通过转职装备贡献的实际人数。
        if !data.is_legacy() && bonds.get("maniShip").is_some_and(|bond| bond.is_active) {
            let bonus = effects::harmony_bonus(season)?;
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
}

struct BondCondition {
    golden: bool,
    downward: bool,
    include_bench: bool,
}

impl BondCondition {
    fn read(data: &AutoChessData, record: &Value) -> Self {
        let template = record["activeConditionTemplate"].str_or_empty();
        let scope = &record["activeCondition"];
        let golden = template == "count_threshold_upward_golden"
            || scope.as_str() == Some("BOARD_ALL_CHESS")
            || scope.as_i64() == Some(3);
        let downward = template == "count_threshold_downward";
        let board_and_deck = scope.as_str() == Some("BOARD_AND_DECK") || scope.as_i64() == Some(1);
        // 规程用 scope 表示备战席，即使 isActiveInDeck 为 false。旧版仍以标志为先。
        let include_bench = !(downward || golden)
            && ((!data.is_legacy() && board_and_deck)
                || record["isActiveInDeck"].as_bool().unwrap_or(board_and_deck));

        Self {
            golden,
            downward,
            include_bench,
        }
    }

    fn includes(&self, economy: &Economy, season: &Value, unit: &Character, member: bool) -> bool {
        if !(economy.is_deployed(unit.inst_id)
            || self.include_bench && economy.in_reserve(unit.inst_id))
        {
            return false;
        }
        if self.golden {
            season["charChessDataDict"][&unit.chess_id]["isGolden"] == true
        } else {
            member
        }
    }

    fn count(
        &self,
        economy: &Economy,
        season: &Value,
        memberships: &BTreeMap<i32, BTreeSet<&str>>,
        id: &str,
    ) -> i32 {
        let counted = economy.characters.values().filter(|unit| {
            self.includes(economy, season, unit, memberships[&unit.inst_id].contains(id))
        });
        (if self.golden {
            // 精锐条件按已部署的实例计数。
            counted.count()
        } else {
            // 其余条件按原型去重，包含独行。
            counted
                .map(|unit| normal_id(season, &unit.chess_id))
                .collect::<BTreeSet<_>>()
                .len()
        }) as i32
    }

    fn status(
        &self,
        record: &Value,
        previous: Option<&BondStatus>,
        char_cnt: i32,
    ) -> RuleResult<Option<BondStatus>> {
        let stack_persist_cnt = previous.map(|bond| bond.stack_persist_cnt).unwrap_or(0);
        let stack_tmp_cnt = previous.map(|bond| bond.stack_tmp_cnt).unwrap_or(0);
        // 最后一名匹配单位离场时须显式通知失活，省略字段无法清除已有状态。
        if char_cnt == 0
            && stack_persist_cnt == 0
            && stack_tmp_cnt == 0
            && !(self.downward && previous.is_some())
        {
            return Ok(None);
        }
        let active_count = number(record, "activeCount")?;
        let is_active = if self.downward {
            let threshold = record["activeParamList"][1]
                .as_str()
                .and_then(|value| value.parse::<i32>().ok())
                .or_internal("无效的卫戍协议盟约生效人数")?;
            char_cnt >= active_count && char_cnt < threshold
        } else {
            char_cnt >= active_count
        };

        Ok(Some(BondStatus {
            bond_identifier: number(record, "identifier")?,
            stack_persist_cnt,
            stack_tmp_cnt,
            char_cnt,
            is_active,
        }))
    }
}
