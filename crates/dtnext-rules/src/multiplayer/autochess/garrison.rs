use std::collections::{BTreeMap, BTreeSet};

use rand::{rngs::StdRng, Rng, SeedableRng};
use serde_json::Value;

use super::super::{AutoChessData, economy::{BondStatus, Character, Economy}};
use super::effect_shop::{character_tier, reward_tier};
use super::{
    add_activated_bond_layer, no_stack, Buff, EffectContext, EffectState, MAX_BOND_LAYERS,
};
use crate::RuleError;

pub(super) fn preparation_bonds(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
    event: &str,
    effects: &EffectState,
) -> Result<i32, RuleError> {
    let mut next_round_coin = 0_i32;
    let board: Vec<_> = economy
        .characters
        .values()
        .filter(|unit| economy.is_deployed(unit.inst_id))
        .collect();
    let bench: Vec<_> = economy
        .characters
        .values()
        .filter(|unit| is_in_reserve(economy, unit))
        .collect();
    for unit in economy.characters.values().flat_map(|unit| {
        let repeats = effects.preparation_bond_triggers(event, unit.inst_id);
        std::iter::repeat_n(unit, repeats)
    }) {
        for effect in preparation_effects(season, economy, unit, event)
            .into_iter()
            .filter(|row| {
                match row
                    .parameter("conditionkey")
                    .and_then(|value| value["valueStr"].as_str())
                {
                    None => true,
                    Some("character_target_inboard") => economy.is_deployed(unit.inst_id),
                    _ => false,
                }
            })
        {
            match effect.key {
                "SERVER_ADD_BOND" => {
                    add_named_layers(season, bonds, effect.text("bond")?, effect.number("count")?);
                }
                "SERVER_ADD_BOND_CHESS_ALL" => {
                    let count = effect.number("count")?;
                    for id in economy.intrinsic.ids(season, &unit.chess_id) {
                        if let Some(status) = bonds.get_mut(id) {
                            add_activated_bond_layer(season, id, status, count);
                        }
                    }
                }
                "SERVER_ONCE_GOLD" if event == "SERVER_PREP_FIN"
                    && (economy.is_deployed(unit.inst_id) || is_in_reserve(economy, unit)) =>
                {
                    let count = effect.number("count")?;
                    if count < 0 {
                        return Err(effect.invalid_parameter("count"));
                    }
                    next_round_coin = next_round_coin.saturating_add(count);
                }
                "SERVER_ADD_BOND_METHOD" => {
                    let names = effect.text("bond")?;
                    let count = match effect.text("add_method")? {
                        "hand_count" => bench.len() as i32,
                        "round_gain_char" => effects.round_gained_characters,
                        "same_row" => {
                            let row = economy.positions[&unit.inst_id].position >> 16;
                            board
                                .iter()
                                .filter(|unit| {
                                    economy.positions[&unit.inst_id].position >> 16 == row
                                })
                                .count() as i32
                        }
                        "same_bond_diff_lv" => {
                            let faction = names.split(',').next().unwrap_or("");
                            let tiers = board
                                .iter()
                                .filter(|unit| economy.intrinsic.has_bond(season, &unit.chess_id, faction))
                                .map(|unit| character_tier(season, &unit.chess_id))
                                .collect::<Result<BTreeSet<_>, _>>()?;
                            tiers.len() as i32
                        }
                        _ => continue,
                    };
                    let mut layers = count.saturating_mul(effect.number("multi")?);
                    if effect.parameter("max").is_some() {
                        layers = layers.min(effect.number("max")?);
                    }
                    add_named_layers(season, bonds, names, layers);
                }
                "SERVER_ADD_BOND_BOARD_EQUIP_CHAR" => {
                    let equipped = board
                        .iter()
                        .filter(|unit| !unit.equip_inst_ids.is_empty())
                        .count();
                    let layers = (equipped as i32).saturating_mul(effect.number("count")?);
                    add_named_layers(season, bonds, effect.text("bond")?, layers);
                }
                "SERVER_ADD_BOND_BOARD_SELL_PRICE" => {
                    let value = board
                        .iter()
                        .map(|unit| unit.sold_price)
                        .fold(0_i32, i32::saturating_add);
                    let layers = value
                        .saturating_mul(effect.number("multi")?)
                        .min(effect.number("max")?);
                    add_named_layers(season, bonds, effect.text("bond")?, layers);
                }
                "SERVER_ADD_REFRESH_CNT_MULTIPLIER_BOND_LAYER" => {
                    let refreshes = i32::try_from(effects.round_refreshes).unwrap_or(i32::MAX);
                    let layers = refreshes
                        .saturating_mul(effect.number("multiplier")?)
                        .min(effect.number("max_layer")?);
                    add_named_layers(season, bonds, effect.text("bond")?, layers);
                }
                "SERVER_ADD_BOND_IN_HAND" => {
                    let layers = effect.number("count")?;
                    for reserve_unit in &bench {
                        for id in economy.intrinsic.ids(season, &reserve_unit.chess_id) {
                            if let Some(status) = bonds.get_mut(id) {
                                add_activated_bond_layer(season, id, status, layers);
                            }
                        }
                    }
                }
                "SERVER_ADD_BOND_ROUND_COIN_COST" => {
                    let interval = effect.number("count")?;
                    if interval <= 0 {
                        return Err(effect.invalid_parameter("count"));
                    }
                    let layers = (effects.round_coin_cost / interval)
                        .saturating_mul(effect.number("layer")?)
                        .min(effect.number("max")?);
                    add_named_layers(season, bonds, effect.text("bond")?, layers);
                }
                "SERVER_ADD_BOND_POSITION" => {
                    let behind = match effect.text("dir")? {
                        "front" => false,
                        "behind" => true,
                        _ => continue,
                    };
                    let adjacent = relative_unit(economy, unit, if behind { -1 } else { 1 });
                    let ids = std::iter::once(unit)
                        .chain(adjacent)
                        .flat_map(|target| economy.intrinsic.ids(season, &target.chess_id))
                        .collect::<BTreeSet<_>>();
                    let count = effect.number("count")?;
                    for id in ids {
                        if let Some(status) = bonds.get_mut(id) {
                            add_activated_bond_layer(season, id, status, count);
                        }
                    }
                }
                "SERVER_ADD_BOND_POSITION_COUNT_SELL_PRICE" => {
                    let adjacent = relative_unit(economy, unit, 1);
                    let multiplier = effect.number("multi")?;
                    for target in std::iter::once(unit).chain(adjacent) {
                        let layer = target.sold_price.saturating_mul(multiplier);
                        for id in economy.intrinsic.ids(season, &target.chess_id) {
                            if let Some(status) = bonds.get_mut(id) {
                                add_activated_bond_layer(season, id, status, layer);
                            }
                        }
                    }
                }
                "SERVER_ADD_BOND_ACTIVATED_MOST_LAYER" => {
                    let highest = bonds
                        .iter_mut()
                        .filter(|(id, status)| status.is_active && !no_stack(season, id))
                        .max_by_key(|(_, status)| {
                            let layers = (status.stack_persist_cnt + status.stack_tmp_cnt)
                                .min(MAX_BOND_LAYERS);
                            (layers, std::cmp::Reverse(status.bond_identifier))
                        });
                    if let Some((id, status)) = highest {
                        add_activated_bond_layer(season, id, status, effect.number("count")?);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(next_round_coin)
}

pub(super) fn start_round(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effects: &mut EffectState,
) -> Result<(), RuleError> {
    let season = context.season;
    let units: Vec<_> = economy
        .characters
        .values()
        .filter(|unit| economy.is_deployed(unit.inst_id))
        .cloned()
        .collect();
    let mut pool: Vec<_> = season["trapShopChessDatas"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, row)| {
            row["itemLevel"]
                .as_i64()
                .is_some_and(|tier| tier <= i64::from(economy.shop_level))
                && row["hideInShop"] != true
        })
        .map(|(id, _)| id.as_str())
        .collect();
    pool.sort_unstable();
    for unit in units {
        for effect in garrison_effects(season, &unit, "SERVER_PREP_START") {
            match effect.key {
                "SERVER_GAIN_RANDOM_EQUIP" if !pool.is_empty() => {
                    let stock = economy.equipment_stock();
                    let available: Vec<_> = pool.iter().copied()
                        .filter(|id| stock.as_ref().is_none_or(|used| used.weight(season, id) > 0))
                        .collect();
                    if available.is_empty() {
                        continue;
                    }
                    let seed = (u64::from(effects.seed as u32) << 32)
                        | (u64::from(context.round) << 24)
                        | u64::from(unit.inst_id as u32);
                    let index = StdRng::seed_from_u64(seed).gen_range(0..available.len());
                    effects.grant_selected_equipment(season, economy, available[index])?;
                }
                "SERVER_UPGRADE_SELF_EQUIP" => promote_equipped(season, economy, &unit)?,
                "SERVER_MOST_BOND" if start_condition(economy, &unit, &effect)? => {
                    effects.grant_highest_population(context, economy, unit.inst_id, None)?;
                }
                "SERVER_POOL_CHAR" if start_condition(economy, &unit, &effect)? => {
                    effects.grant_character_pool(
                        context,
                        economy,
                        effect.text("pool")?,
                        pool_count(&effect)?,
                    )?;
                }
                "SERVER_POOL_EQUIP" if start_condition(economy, &unit, &effect)? => {
                    effects.grant_equipment_pool(
                        season,
                        economy,
                        effect.text("pool")?,
                        pool_count(&effect)?,
                    )?;
                }
                "SERVER_TRIGGER_ANOTHER" | "SERVER_TRIGGER_FRONT_COUNT"
                    if effect.text("event")? == "SERVER_GAIN" =>
                {
                    let steps = if effect.key == "SERVER_TRIGGER_ANOTHER" {
                        if effect.text("scope")? != "front" {
                            continue;
                        }
                        1
                    } else {
                        effect.number("count")?
                    };
                    let targets: Vec<_> = (1..=steps)
                        .filter_map(|step| relative_unit(economy, &unit, step))
                        .cloned()
                        .collect();
                    for target in targets {
                        on_gain(context, &target, economy, effects)?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn start_condition(
    economy: &Economy,
    unit: &Character,
    effect: &Buff<'_>,
) -> Result<bool, RuleError> {
    match effect.text("conditionkey")? {
        "character_target_inboard" => Ok(true),
        "character_same_row" => {
            let row = economy.positions[&unit.inst_id].position >> 16;
            let count = economy
                .characters
                .values()
                .filter(|target| {
                    economy.is_deployed(target.inst_id)
                        && economy.positions[&target.inst_id].position >> 16 == row
                })
                .count() as i32;
            Ok(count >= effect.number("check_count")?)
        }
        _ => Ok(false),
    }
}

fn promote_equipped(
    season: &Value,
    economy: &mut Economy,
    unit: &Character,
) -> Result<(), RuleError> {
    for id in &unit.equip_inst_ids {
        let Some(item) = economy.equipment.get(id) else {
            continue;
        };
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
            .ok_or_else(|| RuleError::internal("缺少卫戍协议进阶装备"))?;
        let item = economy.equipment.get_mut(id).expect("checked equipped item");
        item.chess_id = upgrade.to_owned();
        item.chess_identifier = identifier;
    }
    Ok(())
}

pub(super) fn record_survivor_bonds(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
    characters: &Value,
) -> Result<(), RuleError> {
    let survivors: BTreeSet<_> = characters
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = i32::try_from(row["instanceId"].as_i64()?).ok()?;
            let unit = economy.characters.get(&id)?;
            (row["hpRatio"].as_u64()? > 0 && economy.is_deployed(unit.inst_id)).then_some(id)
        })
        .collect();
    for unit in economy
        .characters
        .values()
        .filter(|unit| economy.is_deployed(unit.inst_id))
    {
        for effect in garrison_effects(season, unit, "SERVER_BATTLE_FIN")
            .filter(|row| row.key == "SERVER_ADD_ACTIVATED_BOND_BY_ALIVE_CHAR")
        {
            let layers = (survivors.len() as i32)
                .saturating_mul(effect.number("count")?)
                .min(effect.number("max_count")?);
            for id in economy.intrinsic.ids(season, &unit.chess_id) {
                if let Some(status) = bonds.get_mut(id) {
                    add_activated_bond_layer(season, id, status, layers);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn end_sale_prices(
    season: &Value,
    economy: &Economy,
) -> Result<Vec<(i32, i32)>, RuleError> {
    let mut prices = Vec::new();
    for unit in economy
        .characters
        .values()
        .filter(|unit| economy.is_deployed(unit.inst_id))
    {
        let mut price = unit.sold_price;
        for effect in preparation_effects(season, economy, unit, "SERVER_PREP_FIN")
            .into_iter()
            .filter(|row| row.key == "SERVER_SELF_SELL_PRICE_DELTA")
        {
            let base = super::effect_shop::character_prices(season, &unit.chess_id)?
                ["chessSoldPrice"]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .ok_or_else(|| effect.invalid_parameter("max"))?;
            let limit = base.saturating_add(effect.number("max")?);
            price = price.saturating_add(effect.number("count")?).min(limit);
        }
        if price != unit.sold_price {
            prices.push((unit.inst_id, price));
        }
    }
    Ok(prices)
}

pub(super) fn on_sale(
    context: &EffectContext<'_>,
    unit: &Character,
    economy: &mut Economy,
    effects: &mut EffectState,
) -> Result<(), RuleError> {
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

pub(super) fn purchase_discount(season: &Value, chess_id: &str) -> Result<i32, RuleError> {
    let mut discount = 0_i32;
    for (_, row) in garrison_rows(season, chess_id, "SERVER_PRICE") {
        if row["effectType"] == "SERVER_CHESS_PRICE" {
            let effect = Buff {
                key: "SERVER_CHESS_PRICE",
                parameters: &row["blackboard"],
            };
            // V3_1 describes 1 coin for these cards. Their normal price is 3 and the
            // catalogue parameter is 2, the amount subtracted from that price.
            discount = discount.saturating_add(effect.number("price")?);
        }
    }
    Ok(discount)
}

pub(super) fn on_gain(
    context: &EffectContext<'_>,
    unit: &Character,
    economy: &mut Economy,
    effects: &mut EffectState,
) -> Result<(), RuleError> {
    let mut executions = 1;
    if let Some(bond) = economy.bonds.get("investShip")
        .filter(|bond| bond.is_active && !context.data.is_legacy())
    {
        let layers = bond.stack_persist_cnt.saturating_add(bond.stack_tmp_cnt);
        let band = effects.directive_band(context.season, context.band_id);
        let effect = super::bond_effect(context.season, band, "investShip");
        for buff in super::buffs(context.season, effect)
            .filter(|buff| buff.key == "bond_layer_char_garrison_bonus")
        {
            // 内容包中首档保留 layer 键，零值可省略。
            let threshold = match buff.parameter("layer") {
                Some(row) if row["value"].is_null() => 0,
                _ => buff.number("layer")?,
            };
            if buff.text("event")? == "SERVER_GAIN" && layers >= threshold {
                executions = executions.max(buff.number("count")?);
            }
        }
    }
    // 同一次获得按触发前的档位执行，每次独立推进成长型特质和奖励抽取。
    for _ in 0..executions {
        execute_gain(context.data, context.season, context.mode_id, unit, economy, effects)?;
    }
    Ok(())
}

fn execute_gain(
    data: &AutoChessData,
    season: &Value,
    mode_id: &str,
    unit: &Character,
    economy: &mut Economy,
    effects: &mut EffectState,
) -> Result<(), RuleError> {
    for (id, row) in garrison_rows(season, &unit.chess_id, "SERVER_GAIN") {
        let Some(key) = row["effectType"].as_str() else {
            continue;
        };
        let effect = Buff {
            key,
            parameters: &row["blackboard"],
        };
        match key {
            "SERVER_ADD_BOND" => {
                grant_named_layers(data, season, mode_id, economy, &effect, effect.number("count")?)?
            }
            "SERVER_ADD_BOND_CHESS_ALL" => {
                // Acquisition stacks the unit's own bonds without activating them.
                let ids = economy.intrinsic.ids(season, &unit.chess_id);
                economy.grant_bond_layers(data, season, mode_id, ids, effect.number("count")?)?;
            }
            "SERVER_ADD_BOND_METHOD" if effect.text("add_method")? == "shoplv" => {
                let layers = economy.shop_level.saturating_mul(effect.number("multi")?);
                grant_named_layers(data, season, mode_id, economy, &effect, layers)?;
            }
            "SERVER_ADD_BOND_UPGRADE_LAYER" => {
                let used = trait_progress(effects, id);
                let extra = used
                    .saturating_mul(effect.number("delta_count")?)
                    .min(effect.number("max_count")?);
                grant_named_layers(
                    data,
                    season,
                    mode_id,
                    economy,
                    &effect,
                    effect.number("count")?.saturating_add(extra),
                )?;
            }
            "SERVER_GAIN_EQUIP" => {
                let chess_id = effect.text("chess")?;
                let count = effect.number("count")?;
                if count < 0 {
                    return Err(effect.invalid_parameter("count"));
                }
                for _ in 0..count {
                    effects.grant_fixed_equipment(season, economy, chess_id)?;
                }
            }
            "SERVER_POOL_EQUIP" => effects.grant_equipment_pool(
                season,
                economy,
                effect.text("pool")?,
                pool_count(&effect)?,
            )?,
            "SERVER_GAIN_SPECIAL_REFRESH_BOND_CHAR" => {
                let bond = effect.text("bond")?;
                if economy.recruitment_bond_available(&season["modeDataDict"][mode_id], bond) {
                    economy.grant_bond_refresh(bond, effect.number("count")?)?;
                }
            }
            "SERVER_SELF_SELL_PRICE_FIXED" => {
                let price = effect.number("price")?;
                if let Some(entry) = economy.characters.get_mut(&unit.inst_id) {
                    entry.sold_price = price;
                }
            }
            "SERVER_GAIN_FREE_REFRESH_COUNT" => {
                grant_free_refreshes(economy, effect.number("count")?)?;
            }
            "SERVER_GAIN_FREE_REFRESH_UPGRADE_COUNT" => {
                let interval = effect.number("n")?;
                if interval <= 0 {
                    return Err(effect.invalid_parameter("n"));
                }
                let used = trait_progress(effects, id);
                let extra = (used / interval)
                    .saturating_mul(effect.number("delta_count")?)
                    .min(effect.number("max_count")?);
                grant_free_refreshes(economy, effect.number("count")?.saturating_add(extra))?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn trait_progress(effects: &mut EffectState, id: &str) -> i32 {
    let family = id
        .strip_suffix("_a")
        .or_else(|| id.strip_suffix("_b"))
        .unwrap_or(id);
    let count = effects.earned_traits.entry(family.to_owned()).or_default();
    let old = *count;
    *count = count.saturating_add(1);
    old
}

fn pool_count(effect: &Buff<'_>) -> Result<u8, RuleError> {
    u8::try_from(effect.number("count")?)
        .ok()
        .filter(|count| *count > 0)
        .ok_or_else(|| effect.invalid_parameter("count"))
}

fn grant_free_refreshes(economy: &mut Economy, count: i32) -> Result<(), RuleError> {
    let count = count.min(i32::from(i8::MAX).saturating_sub(economy.free_refresh_cnt));
    economy.grant_free_refreshes(count)
}

fn grant_named_layers(
    data: &AutoChessData,
    season: &Value,
    mode_id: &str,
    economy: &mut Economy,
    effect: &Buff<'_>,
    layers: i32,
) -> Result<(), RuleError> {
    economy.grant_bond_layers(data, season, mode_id, effect.text("bond")?.split(','), layers)
}

pub(super) fn after_refresh(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
    refreshes: u32,
) -> Result<(), RuleError> {
    for unit in economy
        .characters
        .values()
        .filter(|unit| economy.is_deployed(unit.inst_id) || is_in_reserve(economy, unit))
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

pub(super) fn convert_temporary_bonds(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
) -> Result<(), RuleError> {
    for unit in economy
        .characters
        .values()
        .filter(|unit| economy.is_deployed(unit.inst_id))
    {
        for effect in garrison_effects(season, unit, "SERVER_BATTLE_FIN") {
            let limit = match effect.key {
                "SERVER_CONVERT_TEMP_BOND" => effect.number("count")?,
                "SERVER_CONVERT_TEMP_BOND_BY_BOND_CHAR" => {
                    let counted_bond = effect.text("bond2")?;
                    let count = economy
                        .characters
                        .values()
                        .filter(|unit| {
                            economy.is_deployed(unit.inst_id)
                                && economy.intrinsic.has_bond(season, &unit.chess_id, counted_bond)
                        })
                        .count();
                    (count as i32).saturating_mul(effect.number("count")?)
                }
                _ => continue,
            };
            let id = effect.text("bond")?;
            if let Some(status) = bonds.get_mut(id).filter(|_| !no_stack(season, id)) {
                let layers = status.stack_tmp_cnt.min(limit).max(0);
                status.stack_tmp_cnt -= layers;
                status.stack_persist_cnt = status
                    .stack_persist_cnt
                    .saturating_add(layers)
                    .min(MAX_BOND_LAYERS);
            }
        }
    }
    Ok(())
}

fn add_named_layers(
    season: &Value,
    bonds: &mut BTreeMap<String, BondStatus>,
    ids: &str,
    layers: i32,
) {
    for id in ids.split(',') {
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
    garrison_rows(season, &unit.chess_id, event).filter_map(|(_, row)| {
        Some(Buff {
            key: row["effectType"].as_str()?,
            parameters: &row["blackboard"],
        })
    })
}

fn garrison_rows<'a>(
    season: &'a Value,
    chess_id: &str,
    event: &'a str,
) -> impl Iterator<Item = (&'a str, &'a Value)> {
    season["charChessDataDict"][chess_id]["garrisonIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(move |key| {
            let key = key.as_str()?;
            let row = &season["garrisonDataDict"][key];
            (row["eventType"].as_str() == Some(event)).then_some((key, row))
        })
}

pub(super) fn round_refresh_progress(
    season: &Value, economy: &Economy, refreshes: u32,
) -> Vec<Value> {
    let Ok(count) = i32::try_from(refreshes) else { return Vec::new() };
    economy.characters.values().filter_map(|unit| {
        // Character tooltips use the piece definition's tag and the live
        // instance ID. The actual counter is per round, not the store's
        // revision, and both copies of a multi-bond effect use the same value.
        let tag = season["charChessDataDict"][&unit.chess_id]["showTag"]
            .as_str().filter(|tag| *tag == "single")?;
        garrison_rows(season, &unit.chess_id, "SERVER_PREP_FIN").any(|(_, row)| {
            row["effectType"] == "SERVER_ADD_REFRESH_CNT_MULTIPLIER_BOND_LAYER"
        }).then(|| serde_json::json!({
            "instanceId": unit.inst_id, "tag": tag, "count": count,
        }))
    }).collect()
}

fn is_in_reserve(economy: &Economy, unit: &Character) -> bool {
    economy
        .positions
        .get(&unit.inst_id)
        .is_some_and(|position| {
            economy
                .board_cells
                .character_bench
                .contains(&position.position)
        })
}

fn preparation_effects<'a>(
    season: &'a Value,
    economy: &Economy,
    unit: &Character,
    event: &'a str,
) -> Vec<Buff<'a>> {
    let mut selected = Vec::new();
    for effect in garrison_effects(season, unit, event) {
        if effect.key == "SERVER_FRONT_SAME_EFFECT_PREP_FIN" {
            if let Some(source) = relative_unit(economy, unit, 1) {
                selected.extend(
                    garrison_effects(season, source, event)
                        .filter(|row| row.key != "SERVER_FRONT_SAME_EFFECT_PREP_FIN"),
                );
            }
        } else {
            selected.push(effect);
        }
    }
    selected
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
