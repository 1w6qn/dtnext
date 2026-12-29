mod battle;
mod gain;
mod preparation;
mod start;

pub(super) use battle::{convert_temporary_bonds, record_survivor_bonds};
pub(super) use gain::on_gain;
pub(super) use preparation::{end_sale_prices, preparation_bonds};
pub(super) use start::start_round;

use super::super::economy::{BondStatus, Character, Economy};
use super::shop::reward_tier;
use super::{add_activated_bond_layer, Buff, EffectContext, EffectState};
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

pub(super) fn on_sale(
    context: &EffectContext<'_>,
    unit: &Character,
    economy: &mut Economy,
    effects: &mut EffectState,
) -> RuleResult {
    for effect in garrison_effects(context.season, unit, "SERVER_CHESS_SOLD") {
        match effect.key {
            "SERVER_ONCE_GOLD" => effects.credit_next_round(effect.number("count")?)?,
            "SERVER_MOST_BOND" => effects.grant_highest_population(
                context,
                economy,
                unit.inst_id,
                Some(&unit.chess_id),
            )?,
            "SERVER_SELL_CHESS_GAIN_SPECIAL_GOODS" => {
                let field = format!("pool{}", economy.shop_level);
                let pool = if effect.parameter(&field).is_some() {
                    effect.text(&field)?
                } else {
                    effect.text("max_pool")?
                };
                let tier = reward_tier(pool).ok_or_else(|| effect.invalid_parameter(&field))?;
                effects.queue_sale_recruit(context, economy, tier, unit.inst_id)?;
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn purchase_discount(season: &Value, chess_id: &str) -> RuleResult<i32> {
    // V3_1 标价 1，原价 3，目录参数 2 表示减价金额。
    garrison_buffs(season, chess_id, "SERVER_PRICE")
        .filter(|(_, effect)| effect.key == "SERVER_CHESS_PRICE")
        .try_fold(0_i32, |discount, (_, effect)| {
            Ok(discount.saturating_add(effect.number("price")?))
        })
}

pub(super) fn after_refresh(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
    refreshes: u32,
) -> RuleResult {
    for unit in economy
        .characters
        .values()
        .filter(|unit| economy.is_deployed(unit.inst_id) || economy.in_reserve(unit.inst_id))
    {
        for effect in garrison_effects(season, unit, "SERVER_REFRESH_SHOP")
            .filter(|row| row.key == "SERVER_GAIN_BOND_LAYER_BY_REFRESH_CNT")
        {
            if i64::from(refreshes) == i64::from(effect.number("refresh_cnt")?) {
                add_named_layers(season, bonds, effect.text("bond")?, effect.number("layer")?);
            }
        }
    }
    Ok(())
}

pub(super) fn round_refresh_progress(
    season: &Value,
    economy: &Economy,
    refreshes: u32,
) -> Vec<Value> {
    let Ok(count) = i32::try_from(refreshes) else {
        return Vec::new();
    };
    economy
        .characters
        .values()
        .filter_map(|unit| {
            // 提示使用棋子定义的标签与当前实例 ID。多盟约共享每回合计数，商店刷新不重置。
            let tag = season["charChessDataDict"][&unit.chess_id]["showTag"]
                .as_str()
                .filter(|tag| *tag == "single")?;
            garrison_effects(season, unit, "SERVER_PREP_FIN")
                .any(|effect| effect.key == "SERVER_ADD_REFRESH_CNT_MULTIPLIER_BOND_LAYER")
                .then(|| {
                    serde_json::json!({
                        "instanceId": unit.inst_id, "tag": tag, "count": count,
                    })
                })
        })
        .collect()
}

fn add_named_layers(
    season: &Value,
    bonds: &mut BTreeMap<String, BondStatus>,
    ids: &str,
    layers: i32,
) {
    add_layers(season, bonds, ids.split(','), layers);
}

pub(super) fn add_layers<'a>(
    season: &Value,
    bonds: &mut BTreeMap<String, BondStatus>,
    ids: impl IntoIterator<Item = &'a str>,
    layers: i32,
) {
    for id in ids {
        if let Some(status) = bonds.get_mut(id) {
            add_activated_bond_layer(season, id, status, layers);
        }
    }
}

fn garrison_effects<'a>(
    season: &'a Value,
    unit: &Character,
    event: &'a str,
) -> impl Iterator<Item = Buff<'a>> {
    garrison_buffs(season, &unit.chess_id, event).map(|(_, effect)| effect)
}

fn garrison_buffs<'a>(
    season: &'a Value,
    chess_id: &str,
    event: &'a str,
) -> impl Iterator<Item = (&'a str, Buff<'a>)> {
    season["charChessDataDict"][chess_id]["garrisonIds"]
        .array_items()
        .filter_map(move |key| {
            let id = key.as_str()?;
            let row = &season["garrisonDataDict"][id];
            (row["eventType"] == event).then_some((
                id,
                Buff {
                    key: row["effectType"].as_str()?,
                    parameters: &row["blackboard"],
                },
            ))
        })
}

fn same_row_count(economy: &Economy, unit: &Character) -> i32 {
    let row = economy.positions[&unit.inst_id].position >> 16;
    economy
        .deployed()
        .filter(|target| economy.positions[&target.inst_id].position >> 16 == row)
        .count() as i32
}

fn relative_unit<'a>(
    economy: &'a Economy,
    unit: &Character,
    distance: i32,
) -> Option<&'a Character> {
    let origin = economy.positions.get(&unit.inst_id)?;
    if !economy.board_cells.battlefield.contains(&origin.position) {
        return None;
    }
    let position = adjacent_tile(origin.position, origin.direction, distance)?;
    economy
        .positions
        .values()
        .find(|row| row.chess_type == 0 && row.position == position)
        .and_then(|row| economy.characters.get(&row.inst_id))
}

fn adjacent_tile(position: i32, direction: u8, distance: i32) -> Option<i32> {
    let (row, col) = match direction {
        0 => (1, 0),
        1 => (0, 1),
        2 => (-1, 0),
        3 => (0, -1),
        _ => return None,
    };
    let row = (position >> 16) + row * distance;
    let col = (position & 0xffff) + col * distance;
    (0..=0xffff).contains(&col).then_some((row << 16) | col)
}
