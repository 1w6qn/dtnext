use super::paradigms::{max_chaos_slots, next_paradigm, paradigms, pick};
use super::*;

pub(super) fn totem_options(pkg: &Package) -> Option<Vec<&str>> {
    let data = pkg.rogue_module(THEME)?.table("TotemBuff")?.list("TotemBuffDatas")?;
    let mut options = Vec::new();
    for i in 0..data.len() {
        let entry = data.table(i)?;
        let id = entry.nonempty_str("Key")?;
        let row = entry.table("Value")?;
        if row.enum_value("Color")? > 0 && !id.contains("_boss") {
            options.push(id);
        }
    }
    Some(options)
}

pub(crate) fn random_totem(state: &mut PlayerState, current: &Value, pkg: &Package, salt: &str) -> Option<String> {
    pick_totem(pkg, &mut rng_for(state, current, salt))
}

pub(crate) fn pick_totem(pkg: &Package, rng: &mut SeededRng) -> Option<String> {
    pick(&totem_options(pkg)?, rng).map(|id| (*id).to_owned())
}

pub(crate) fn totem_affix(
    state: &mut PlayerState, current: &Value, pkg: &Package, piece: &str, index: &str,
) -> Option<String> {
    let chance = difficulty_effects::current(pkg, current).totem_chance();
    if chance <= 0.0 { return None; }
    let mut rng = rng_for(state, current, &format!("totem-affix|{index}"));
    if rng.next_f64() >= chance {
        return None;
    }
    let module = pkg.rogue_module(THEME)?.table("TotemBuff")?;
    let board = module.dict_record("TotemBuffDatas", piece)?;
    if board.str("CombineGroupName") != Some("normal") {
        return None;
    }
    let allowed = match board.enum_name("Pos", "enum__Torappu_RoguelikeTotemPosType")? {
        "LOCATION" => ["rogue_3_totem_enchant_1", "rogue_3_totem_enchant_4"],
        "EFFECT" => ["rogue_3_totem_enchant_2", "rogue_3_totem_enchant_3"],
        _ => return None,
    };
    let ids = module.records("SubBuffs").filter_map(|entry| entry.str("Key"))
        .filter(|id| allowed.contains(id)).collect::<Vec<_>>();
    pick(&ids, &mut rng).map(|id| (*id).to_owned())
}

pub(crate) fn take_prediction(current: &mut Value) -> Option<String> {
    if current["module"]["chaos"]["predict"]
        .as_str()
        .is_some_and(|id| !id.is_empty())
    {
        return None;
    }
    current
        .pointer_mut("/module/totem/predictTotemId")?
        .take()
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

pub(crate) fn enter_zone(state: &mut PlayerState, current: &mut Value, pkg: &Package, zone: i64) -> RuleResult {
    if current["game"]["theme"].as_str() != Some(THEME) || !(1..=7).contains(&zone) {
        return Ok(());
    }
    let buffs = difficulty_effects::current(pkg, current);
    let destination = format!("zone_{zone}");
    // Difficulty and owned sources run now. Frozen growth runs after the chaos
    // transition, at the pre-existing post-entry hook; never consume it twice.
    let active = View::new(THEME).with_package(pkg).with_current(current).active(Phase::EnterFloor);
    let vision: i64 = active.numbers(EffectQuery::new("zone_into_reward", "count", Stack::Sum)
        .with_label("id", "rogue_3_vision").with_label("zone", &destination))
        .map(|n| n as i64).sum();
    if vision != 0 { grant_vision(state, current, pkg, vision); }
    let added = if (2..=6).contains(&zone) {
        3 + (zone - 2) * buffs.count("chaos.increment")
    } else {
        0
    };
    change(state, current, pkg, added)?;
    match rogue_3_modes::investigation(current) {
        Some(11) => change_vision(current, pkg, -2),
        Some(13) if zone == 1 => change(state, current, pkg, 12)?,
        _ => {}
    }
    let view = View::new(THEME).with_package(pkg).with_current(current);
    let band = view.bands(Phase::EnterFloor, false);
    let predictor = view.definition(Phase::EnterFloor, "rogue_3_feature_predict_1");
    let division = band.numbers(EffectQuery::new("predict_totem_or_chaos", "division", Stack::Max))
        .chain(predictor.numbers(EffectQuery::new("predict_totem_or_chaos", "division", Stack::Max)))
        .map(|n| n as i64).max();
    if division.is_some_and(|threshold| current["module"]["chaos"]["level"].i64_or_zero() < threshold) {
        current["module"]["chaos"]["predict"] = json!("");
        current["module"]["totem"]["predictTotemId"] =
            json!(random_totem(state, current, pkg, &format!("predict|{zone}")).unwrap_or_default());
    } else {
        let data = chaos_data(pkg).or_internal("缺少坍缩模块配置")?;
        let slots = max_chaos_slots(&data)?;
        let list: Vec<_> = current["module"]["chaos"]["chaosList"].array_items()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let old = current["module"]["chaos"]["predict"].str_or_empty();
        let next = next_paradigm(
            &paradigms(&data)?,
            &list,
            slots,
            old,
            &mut rng_for(state, current, &format!("predict|{zone}")),
        )
        .map(|(_, id)| id)
        .unwrap_or_default();
        current["module"]["chaos"]["predict"] = json!(next);
        current["module"]["totem"]["predictTotemId"] = Value::Null;
    }
    Ok(())
}
