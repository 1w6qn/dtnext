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
