use super::*;

pub(crate) fn effective_vision_max(pkg: &Package, inventory: &Value) -> i64 {
    let base = exploration::vision_max(pkg, THEME).unwrap_or(6).max(0);
    inventory["relic"].object_values()
        .filter_map(|relic| relic["id"].as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| {
            let buffs = relic_buffs(pkg, THEME, id)?;
            if !buffs.iter().any(|buff| buff.key == "vision_limitation_up") {
                return None;
            }
            buffs.iter().filter(|buff| buff.key == "layer_vision")
                .filter_map(|buff| buff.num("max"))
                .filter(|&max| max.is_finite() && max.fract() == 0.0 && max <= f64::from(i32::MAX))
                .map(|max| max as i64)
                .max()
        })
        .fold(base, i64::max)
}

pub(crate) fn sync_vision_cap(current: &mut Value, pkg: &Package) {
    let max = effective_vision_max(pkg, &current["inventory"]);
    let value = exploration::vision_value(&current["module"]);
    exploration::set_vision_value(&mut current["module"], value, Some(max));
}

pub(crate) fn grant_vision(
    state: &mut PlayerState, current: &mut Value, pkg: &Package, delta: i64,
) {
    let before = exploration::vision_value(&current["module"]);
    change_vision(current, pkg, delta);
    let gain = exploration::vision_value(&current["module"]).saturating_sub(before);
    if gain > 0 {
        run_counter_add(state, &["samiVisionGained"], gain);
    }
}

pub(crate) fn change_vision(current: &mut Value, pkg: &Package, delta: i64) {
    let max = effective_vision_max(pkg, &current["inventory"]);
    let before = exploration::vision_value(&current["module"]);
    let value = before.saturating_add(delta).clamp(0, max);
    exploration::set_vision_value(&mut current["module"], value, Some(max));
    if value >= before {
        return;
    }
    let recovery = if delta < 0 {
        content::inventory_buffs(pkg, current, THEME, false)
            .filter(|buff| buff.key == "extra_gain_on_cost"
                && buff.label_value("id1") == Some("rogue_3_vision")
                && buff.label_value("id2") == Some("rogue_3_hp"))
            .filter_map(|buff| buff.num("gain"))
            .filter(|gain| gain.is_finite() && *gain > 0.0 && gain.fract() == 0.0)
            .map(|gain| gain as i64)
            .max().unwrap_or(0)
    } else { 0 };
    let damage = if has_paradigm(current, "rogue_3_chaos_8_a") {
        2
    } else {
        i64::from(has_paradigm(current, "rogue_3_chaos_8"))
    };
    if damage > 0 {
        let hp = &mut current["player"]["property"]["hp"];
        for key in ["current", "max"] {
            hp[key] = json!(hp[key].as_i64().unwrap_or(1).saturating_sub(damage).max(1));
        }
    }
    if recovery > 0 {
        let hp = &mut current["player"]["property"]["hp"];
        let before = hp["current"].i64_or_zero();
        let max = hp["max"].i64_or_zero();
        if before < max {
            hp["current"] = json!(before.saturating_add(recovery).min(max));
        }
    }
}
