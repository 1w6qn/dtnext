//! Narrow inputs to the shop sampler: shared stock accounting and garrison pool definitions.

pub mod equipment_stock {
    use std::collections::BTreeMap;

    use serde_json::Value;

    pub(in super::super) const GREYY_EQUIPMENT: &[&str] = &[
        "trap_1132_acarm132",
        "trap_1124_acarm124",
        "trap_1063_acarm063",
    ];

    #[derive(Debug, Clone, Default)]
    pub(in super::super) struct EquipmentStock {
        used: BTreeMap<String, usize>,
        pub(in super::super) expansion: bool,
    }

    impl EquipmentStock {
        pub(in super::super) fn include(&mut self, chess_id: &str) {
            *self.used.entry(chess_id.to_owned()).or_default() += 1;
        }

        pub(in super::super) fn release(&mut self, chess_id: &str) {
            if let Some(count) = self.used.get_mut(chess_id) {
                *count = count.saturating_sub(1);
            }
        }

        pub(in super::super) fn weight(&self, season: &Value, chess_id: &str) -> usize {
            let normal = season["chessNormalIdLookupDict"][chess_id].as_str().unwrap_or(chess_id);
            let row = &season["trapShopChessDatas"][normal];
            if row["hideInShop"] == true {
                return 1;
            }
            let capacity: usize = match row["itemLevel"].as_u64() {
                Some(_) if self.expansion && row["trapId"].as_str().is_some_and(|id| GREYY_EQUIPMENT.contains(&id)) => 10,
                Some(1) => 4,
                Some(2) if row["trapId"] == "trap_1114_acarm114" => 5,
                Some(2) => 6,
                // 四阶实测范围为 6～8，逐件数量未明。
                Some(3..=5) => 7,
                Some(6) => 3,
                _ => return 1,
            };
            let count = |id: &str| self.used.get(id).copied().unwrap_or(0);
            let golden = row["goldenItemId"].as_str().filter(|id| !id.is_empty());
            let occupied = count(normal) + golden.map_or(0, |id| count(id) * 2);
            let cost = if golden == Some(chess_id) { 2 } else { 1 };
            capacity.saturating_sub(occupied) / cost
        }
    }
}

pub mod garrison_pools {
    use dtnext_rules_core::prelude::*;

    // V3_1 describes the rare outcome only qualitatively. Use local 1-in-10 odds.
    pub(in super::super) const RARE_ODDS: usize = 10;

    const STANDARD_HAMMER: &[&str] = &["trap_1041_acarm041"];
    const SPECIAL_HAMMERS: &[&str] = &[
        "trap_1042_acarm042",
        "trap_1043_acarm043",
        "trap_1044_acarm044",
        "trap_1045_acarm045",
        "trap_1140_acarm140",
    ];
    const ULTIMATE_HAMMER: &[&str] = &["trap_1155_acarm155"];
    const COIN_AND_TEA: &[&str] = &["trap_1066_acarm066", "trap_1050_acarm050"];
    const MIMIC_MATERIAL: &[&str] = &["trap_1069_acarm069"];

    pub(in super::super) fn equipment_cards<'a>(
        season: &'a Value,
        pool_id: &str,
    ) -> RuleResult<(Vec<&'a str>, Vec<&'a str>)> {
        let (common, rare): (&[&str], &[&str]) = match pool_id {
            "pool_equip_kathe_0" => (STANDARD_HAMMER, SPECIAL_HAMMERS),
            "pool_equip_rockr" => (SPECIAL_HAMMERS, ULTIMATE_HAMMER),
            "pool_equip_pasngr" => (COIN_AND_TEA, MIMIC_MATERIAL),
            "pool_equip_greyy" => (crate::multiplayer::autochess::equipment_stock::GREYY_EQUIPMENT, &[]),
            _ => {
                return Err(RuleError::internal(format!(
                    "卫戍协议专用装备池未配置 {pool_id}"
                )))
            }
        };
        Ok((
            equipment_by_trap(season, common)?,
            equipment_by_trap(season, rare)?,
        ))
    }

    pub(in super::super) fn character_members(pool_id: &str) -> RuleResult<&'static [&'static str]> {
        match pool_id {
            "pool_chess_glady" => Ok(&[
                "char_143_ghost",
                "char_218_cuttle",
                "char_4137_udflow",
                "char_263_skadi",
            ]),
            _ => Err(RuleError::internal(format!(
                "卫戍协议专用干员池未配置 {pool_id}"
            ))),
        }
    }

    fn equipment_by_trap<'a>(season: &'a Value, trap_ids: &[&str]) -> RuleResult<Vec<&'a str>> {
        let rows = season["trapChessDataDict"].as_object().or_internal("缺少卫戍协议装备表")?;
        trap_ids
            .iter()
            .map(|trap| {
                let mut cards = rows.iter().filter(|(_, row)| {
                    row["charId"].as_str() == Some(*trap) && row["isGolden"] == false
                });
                let card = cards
                    .next()
                    .filter(|_| cards.next().is_none())
                    .ok_or_else(|| RuleError::internal(format!("卫戍协议专用装备身份不唯一 {trap}")))?;
                Ok(card.0.as_str())
            })
            .collect()
    }
}
