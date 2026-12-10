use serde_json::Value;

use crate::RuleError;

// V3_1 describes the rare outcome only qualitatively. Use local 1-in-10 odds.
pub(super) const RARE_ODDS: usize = 10;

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
const GREYY_EQUIPMENT: &[&str] = &[
    "trap_1132_acarm132",
    "trap_1124_acarm124",
    "trap_1063_acarm063",
];

pub(super) fn equipment_cards<'a>(
    season: &'a Value,
    pool_id: &str,
) -> Result<(Vec<&'a str>, Vec<&'a str>), RuleError> {
    let (common, rare): (&[&str], &[&str]) = match pool_id {
        "pool_equip_kathe_0" => (STANDARD_HAMMER, SPECIAL_HAMMERS),
        "pool_equip_rockr" => (SPECIAL_HAMMERS, ULTIMATE_HAMMER),
        "pool_equip_pasngr" => (COIN_AND_TEA, MIMIC_MATERIAL),
        "pool_equip_greyy" => (GREYY_EQUIPMENT, &[]),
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

pub(super) fn character_members(pool_id: &str) -> Result<&'static [&'static str], RuleError> {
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

fn equipment_by_trap<'a>(season: &'a Value, trap_ids: &[&str]) -> Result<Vec<&'a str>, RuleError> {
    let Some(rows) = season["trapChessDataDict"].as_object() else {
        return Err(RuleError::internal("缺少卫戍协议装备表"));
    };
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
