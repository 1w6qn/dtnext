use super::*;
use rand::{rngs::StdRng, Rng};

pub(in super::super) fn start_round(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effects: &mut EffectState,
) -> RuleResult {
    let season = context.season;
    let units: Vec<_> = economy.deployed().cloned().collect();
    let pool = round_equipment_pool(season, economy.shop_level);
    for unit in units {
        let mut equipment_rng = None;
        for effect in garrison_effects(season, &unit, "SERVER_PREP_START") {
            match effect.key {
                "SERVER_GAIN_RANDOM_EQUIP" if !pool.is_empty() => {
                    // 同一干员的多次随机配发共用一个随机序列，每件都按更新后的库存抽取。
                    let rng = equipment_rng
                        .get_or_insert_with(|| effects.reward_rng(context.round, unit.inst_id));
                    grant_random_equipment(season, economy, effects, rng, &pool)?;
                }
                "SERVER_UPGRADE_SELF_EQUIP" => promote_equipped(season, economy, &unit)?,
                "SERVER_MOST_BOND" if start_condition(economy, &unit, &effect)? => {
                    effects.grant_highest_population(context, economy, unit.inst_id, None)?;
                }
                "SERVER_POOL_CHAR" | "SERVER_POOL_EQUIP"
                    if start_condition(economy, &unit, &effect)? =>
                {
                    let pool = effect.text("pool")?;
                    let count = effect.positive_byte("count")?;
                    if effect.key == "SERVER_POOL_CHAR" {
                        effects.grant_character_pool(context, economy, pool, count)?;
                    } else {
                        effects.grant_equipment_pool(season, economy, pool, count)?;
                    }
                }
                "SERVER_TRIGGER_ANOTHER" | "SERVER_TRIGGER_FRONT_COUNT"
                    if effect.text("event")? == "SERVER_GAIN" =>
                {
                    for target in front_targets(economy, &unit, &effect)? {
                        on_gain(context, &target, economy, effects)?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn start_condition(economy: &Economy, unit: &Character, effect: &Buff<'_>) -> RuleResult<bool> {
    match effect.text("conditionkey")? {
        "character_target_inboard" => Ok(true),
        "character_same_row" => Ok(same_row_count(economy, unit) >= effect.number("check_count")?),
        _ => Ok(false),
    }
}

fn front_targets(
    economy: &Economy,
    unit: &Character,
    effect: &Buff<'_>,
) -> RuleResult<Vec<Character>> {
    let steps = if effect.key == "SERVER_TRIGGER_ANOTHER" {
        if effect.text("scope")? != "front" {
            return Ok(Vec::new());
        }
        1
    } else {
        effect.number("count")?
    };
    Ok((1..=steps)
        .filter_map(|step| relative_unit(economy, unit, step))
        .cloned()
        .collect())
}

fn round_equipment_pool(season: &Value, shop_level: i32) -> Vec<&str> {
    let mut pool: Vec<_> = season["trapShopChessDatas"]
        .object_entries()
        .filter(|(_, row)| {
            row["itemLevel"]
                .as_i64()
                .is_some_and(|tier| tier <= i64::from(shop_level))
                && row["hideInShop"] != true
        })
        .map(|(id, _)| id.as_str())
        .collect();
    pool.sort_unstable();
    pool
}

fn grant_random_equipment(
    season: &Value,
    economy: &mut Economy,
    effects: &mut EffectState,
    rng: &mut StdRng,
    pool: &[&str],
) -> RuleResult {
    let stock = economy.equipment_stock();
    let available: Vec<_> = pool
        .iter()
        .copied()
        .filter(|id| {
            stock
                .as_ref()
                .is_none_or(|used| used.weight(season, id) > 0)
        })
        .collect();
    if available.is_empty() {
        return Ok(());
    }
    let index = rng.gen_range(0..available.len());
    effects.grant_selected_equipment(season, economy, available[index])
}

fn promote_equipped(season: &Value, economy: &mut Economy, unit: &Character) -> RuleResult {
    for id in &unit.equip_inst_ids {
        let item = some_or!(economy.equipment.get(id), continue);
        let table = &season["trapChessDataDict"];
        let Some(upgrade) = table[&item.chess_id]["upgradeChessId"]
            .as_str()
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        // 已佩戴的基础件已占一份，直接进阶只需再占一份。
        if !economy.equipment_available(season, &item.chess_id) {
            continue;
        }
        let identifier = table[upgrade]["identifier"]
            .as_i64()
            .and_then(|value| i32::try_from(value).ok())
            .or_internal("缺少卫戍协议进阶装备")?;
        let item = economy
            .equipment
            .get_mut(id)
            .expect("checked equipped item");
        item.chess_id = upgrade.to_owned();
        item.chess_identifier = identifier;
    }
    Ok(())
}
