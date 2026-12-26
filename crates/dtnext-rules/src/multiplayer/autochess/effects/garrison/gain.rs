use super::super::{bond_effect, buffs};
use super::*;

pub(in super::super) fn on_gain(
    context: &EffectContext<'_>,
    unit: &Character,
    economy: &mut Economy,
    effects: &mut EffectState,
) -> RuleResult {
    // 同一次获得按触发前的档位执行，每次独立推进成长型特质和奖励抽取。
    let executions = gain_executions(context, economy, effects)?;
    for _ in 0..executions {
        execute_gain(context, unit, economy, effects)?;
    }
    Ok(())
}

fn gain_executions(
    context: &EffectContext<'_>,
    economy: &Economy,
    effects: &EffectState,
) -> RuleResult<i32> {
    let Some(bond) = economy
        .bonds
        .get("investShip")
        .filter(|bond| bond.is_active && !context.data.is_legacy())
    else {
        return Ok(1);
    };
    let mut executions = 1;
    let layers = bond.stack_persist_cnt.saturating_add(bond.stack_tmp_cnt);
    let band = effects.directive_band(context.season, context.band_id);
    let effect = bond_effect(context.season, band, "investShip");
    for buff in
        buffs(context.season, effect).filter(|buff| buff.key == "bond_layer_char_garrison_bonus")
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
    Ok(executions)
}

fn execute_gain(
    context: &EffectContext<'_>,
    unit: &Character,
    economy: &mut Economy,
    effects: &mut EffectState,
) -> RuleResult {
    let season = context.season;
    for (id, effect) in garrison_buffs(season, &unit.chess_id, "SERVER_GAIN") {
        match effect.key {
            "SERVER_ADD_BOND" => {
                grant_named_layers(context, economy, &effect, effect.number("count")?)?
            }
            "SERVER_ADD_BOND_CHESS_ALL" => {
                // 获得干员时可给自身盟约叠层，保留原激活状态。
                let ids = economy.intrinsic.ids(season, &unit.chess_id);
                economy.grant_bond_layers(context, ids, effect.number("count")?)?;
            }
            "SERVER_ADD_BOND_METHOD" if effect.text("add_method")? == "shoplv" => {
                let layers = economy.shop_level.saturating_mul(effect.number("multi")?);
                grant_named_layers(context, economy, &effect, layers)?;
            }
            "SERVER_ADD_BOND_UPGRADE_LAYER" => {
                let layers = growing_count(effects, id, &effect, 1)?;
                grant_named_layers(context, economy, &effect, layers)?;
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
                effect.positive_byte("count")?,
            )?,
            "SERVER_GAIN_SPECIAL_REFRESH_BOND_CHAR" => {
                let bond = effect.text("bond")?;
                if economy.recruitment_bond_available(context.mode(), bond) {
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
                let interval = effect.positive("n")?;
                grant_free_refreshes(economy, growing_count(effects, id, &effect, interval)?)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn growing_count(
    effects: &mut EffectState,
    id: &str,
    effect: &Buff<'_>,
    interval: i32,
) -> RuleResult<i32> {
    let family = id
        .strip_suffix("_a")
        .or_else(|| id.strip_suffix("_b"))
        .unwrap_or(id);
    let count = effects.earned_traits.entry(family.to_owned()).or_default();
    let old = *count;
    *count = count.saturating_add(1);
    let extra = (old / interval)
        .saturating_mul(effect.number("delta_count")?)
        .min(effect.number("max_count")?);
    Ok(effect.number("count")?.saturating_add(extra))
}

fn grant_free_refreshes(economy: &mut Economy, count: i32) -> RuleResult {
    let count = count.min(i32::from(i8::MAX).saturating_sub(economy.free_refresh_cnt));
    economy.grant_free_refreshes(count)
}

fn grant_named_layers(
    context: &EffectContext<'_>,
    economy: &mut Economy,
    effect: &Buff<'_>,
    layers: i32,
) -> RuleResult {
    let ids = effect.text("bond")?.split(',');
    economy.grant_bond_layers(context, ids, layers)
}
