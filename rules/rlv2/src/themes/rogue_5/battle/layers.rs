use super::*;

pub(super) fn change_layers(
    pkg: &Package,
    current: &mut Value,
    effect: &str,
    change: impl Fn(&RelicBuff, i64) -> i64,
) -> bool {
    let items = some_or!(current["inventory"]["relic"].as_object_mut(), return false);
    let mut changed = false;
    for item in items.values_mut() {
        let buffs = some_or!(item["id"].as_str().and_then(|id| relic_buffs(pkg, THEME, id)), continue);
        let buff = some_or!(buffs.iter().find(|buff| buff.key == effect), continue);
        let prev = item["layer"].as_i64().unwrap_or(-1);
        let next = change(buff, prev.max(0)).clamp(0, buff.num("max").unwrap_or(0.0) as i64);
        if prev != next {
            item["layer"] = json!(next);
            changed = true;
        }
    }
    changed
}

/// A committed payment is one trigger regardless of the number of hit points.
pub(crate) fn record_hp_cost(pkg: &Package, current: &mut Value, paid: i64) -> bool {
    paid > 0 && crate::battle::layers::advance(pkg, current, THEME, "layer_item_cost", |_, buff| {
        (buff.label_value("id") == Some("rogue_5_hp")).then_some(1)
    })
}

pub(crate) fn advance_winning_layers(
    pkg: &Package, current: &mut Value, battle_seed: u64,
) -> bool {
    crate::battle::layers::advance(pkg, current, THEME, "layer_after_battle_data", |slot, buff| {
        if buff.num("is_success") != Some(1.0) || buff.label_value("suffix").is_some() {
            return None;
        }
        let probability = buff.num("prob").unwrap_or(1.0);
        let mut rng = SeededRng::new(seed(battle_seed as i64, THEME, slot));
        ((0.0..=1.0).contains(&probability) && rng_chance(&mut rng, probability))
            .then(|| buff.num("scale").unwrap_or(1.0) as i64)
    })
}

pub(crate) fn finish_band_node(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &mut Value, battle: bool,
) {
    use crate::buffs::{EffectQuery, Phase, Stack, View};
    let zone = player["cursor"]["zone"].i64_or_zero();
    let location = if crate::portal::is_sky_zone(current, zone) { "node_sky" } else { "node" };
    let node = if battle { "BAT" } else { "NOBAT" };
    let effects = View::for_run(pkg, current).bands(Phase::Map, false);
    let cost = effects.amount(EffectQuery::new("node_finish_cost", "count", Stack::Sum)
        .with_label("id", "rogue_5_hp").with_label(location, node))
        .filter(|n| n.is_finite() && *n > 0.0 && n.fract() == 0.0).unwrap_or_default() as i64;
    let paid = inventory::spend_hp_keep_one(state, THEME, player, cost);
    record_hp_cost(pkg, current, paid);
}

pub(crate) fn failure_protection(
    pkg: &Package, current: &Value, stage: &str, kind: i64, zone_end: bool,
) -> Option<(String, i64)> {
    let stage = pkg.rogue_detail(THEME)?.dict_record("Stages", stage)?;
    if zone_end || kind & 4 != 0 || stage.i64("IsBoss")? != 0 { return None; }
    content::active_relic_buffs(pkg, current, THEME).find_map(|(slot, buffs)| {
        let hp = buffs.iter().find(|buff| buff.key == "battle_fail_protect")?.num("hp")?;
        (hp.is_finite() && hp >= 1.0 && hp.fract() == 0.0)
            .then(|| (slot.as_str().to_owned(), hp as i64))
    })
}

pub(crate) fn update_copper_owned(pkg: &Package, current: &mut Value) -> bool {
    let owned = crate::rogue_5_copper::lucky_counts(pkg, current, None, false);
    change_layers(pkg, current, "layer_copper_owned", |buff, _| {
        buff.text("lucky_level")
            .and_then(|kind| owned.get(kind.as_str()).copied())
            .unwrap_or(0)
    })
}

pub(crate) fn advance_battle_layers(
    state: &mut PlayerState,
    pkg: &Package,
    sky_victory: bool,
    gained_candles: i64,
) -> RuleResult {
    if !sky_victory && gained_candles <= 0 {
        return Ok(());
    }
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(()));
    let mut changed = false;
    if sky_victory {
        changed |= change_layers(pkg, &mut current, "layer_pass_sky_battle", |_, layer| {
            layer + 1
        });
    }
    if gained_candles > 0 {
        changed |= change_layers(pkg, &mut current, "layer_battle_get_candle", |_, layer| {
            layer + gained_candles
        });
    }
    if changed {
        state.set_value(
            &["rlv2", "current", "inventory", "relic"],
            current["inventory"]["relic"].take(),
        )?;
    }
    Ok(())
}
