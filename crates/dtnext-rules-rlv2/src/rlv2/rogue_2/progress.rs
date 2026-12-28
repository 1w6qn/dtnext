use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::super::*;
use common::increment;

pub(crate) const THEME: &str = "rogue_2";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
const DEVELOPMENT: &[&str] = &["rlv2", "run", "caerulaDevelopment"];

const SAN_ZONES: &[&str] = &["rlv2", "run", "caerulaSanZones"];
const DICE: &[&str] = &["rlv2", "run", "caerulaDice"];
const MUTATION: &[&str] = &["rlv2", "run", "caerulaMutation"];

pub(in crate::rlv2) fn note_zone(state: &mut PlayerState, current: &Value, zone: i64) -> RuleResult {
    let mut zones = crate::ext::ext_read::<Vec<Value>>(state, SAN_ZONES)?.unwrap_or_default();
    let id = format!("zone_{zone}");
    if !zones.iter().any(|entry| entry["zoneId"] == id) {
        zones.push(json!({"zoneId":id, "san":super::combat::light(current)}));
        crate::ext::ext_set(state, SAN_ZONES, Value::Array(zones))?;
    }
    Ok(())
}

pub(in crate::rlv2) fn note_roll(state: &mut PlayerState, result: &Value) -> RuleResult {
    let (Some(id), Some(roll)) = (result["diceEventId"].as_str(), result["diceRoll"].as_i64()) else {
        return Ok(());
    };
    if !id.is_empty() {
        let mut rolls = crate::ext::ext_read::<Vec<Value>>(state, DICE)?.unwrap_or_default();
        rolls.push(json!({"id":id, "result":roll}));
        crate::ext::ext_set(state, DICE, Value::Array(rolls))?;
    }
    Ok(())
}

pub(in crate::rlv2) fn run_mutation(state: &mut PlayerState) -> Option<String> {
    let history = crate::ext::ext_get(state, MUTATION)?;
    history.field_str("id").filter(|id| !id.is_empty()).map(str::to_owned)
}

pub(in crate::rlv2) fn note_mutation(
    state: &mut PlayerState,
    id: &str,
    gained: Vec<Value>,
) -> RuleResult {
    let mut history = crate::ext::ext_get(state, MUTATION).unwrap_or_else(|| json!({"id":id,"chars":[]}));
    let chars = history["chars"].as_array_mut().or_internal("排异记录无效")?;
    chars.extend(gained);
    crate::ext::ext_set(state, MUTATION, history)?;
    Ok(())
}

pub(in crate::rlv2) fn history(state: &mut PlayerState, end: i64, object: &mut Map<String, Value>) {
    let zones = crate::ext::ext_get(state, SAN_ZONES).unwrap_or_else(|| json!([]));
    let dice = crate::ext::ext_get(state, DICE).unwrap_or_else(|| json!([]));
    let mutation = crate::ext::ext_get(state, MUTATION).unwrap_or_else(|| json!({"id":"","chars":[]}));
    object.insert("san".into(), json!({"end":end,"zone":zones}));
    object.insert("dice".into(), dice);
    object.insert("mutation".into(), mutation);
}

fn sync_bands(pkg: &Package, collect: &mut Value, unlocked: &Value) {
    for band in super::super::growth_bands::for_package(pkg).owned(THEME, Some(unlocked)) {
        collect["band"][band] = json!({"state":1,"progress":[0,1]});
    }
}

pub(in crate::rlv2) fn sync_upgraded_bands(state: &mut PlayerState, pkg: &Package, unlocked: &Value) -> RuleResult {
    let path = ["rlv2", "outer", THEME, "collect"];
    let mut collect = state.get(&path).unwrap_or_else(|| json!({}));
    sync_bands(pkg, &mut collect, unlocked);
    state.set_value(&path, collect)?;
    Ok(())
}

fn sync_collect(state: &mut PlayerState, pkg: &Package, outer: &mut Value, detail: &Record<'_>, now: i64) {
    let unlocked = outer["buff"]["unlocked"].clone();
    let counts = ExplorationCounts::load(state, THEME);
    let normal_clear = counts.endings("NORMAL").next().is_some();
    let normal_started =
        normal_clear || outer["collect"]["mode"]["MONTH_TEAM"]["state"].as_i64() == Some(1);
    let highest = best_normal_grade(outer, &counts);
    let completed = highest.or_else(|| normal_clear.then_some(0));
    let collect = &mut outer["collect"];
    sync_bands(pkg, collect, &unlocked);
    for mode in ["EASY", "NORMAL"] {
        collect["mode"][mode] = json!({"state":1,"progress":null});
    }
    for choice in 1..=3 {
        collect["recruitSet"][format!("recruit_group_{choice}")] =
            json!({"state":1,"progress":null});
    }
    common::sync_random_group(outer, normal_started);
    common::sync_grade(outer, "EASY", 0, 1);
    for (grade, row) in common::mode_grades(detail, "NORMAL") {
        if !common::enrollment_open(detail, row.str("EnrollId"), now) {
            continue;
        }
        common::sync_grade(outer, "NORMAL", grade, common::normal_grade_state(grade, completed));
    }
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    mode: &str,
    grade: i64,
    now: i64,
) -> RuleResult {
    let mut outer = state.get(OUTER).unwrap_or_else(|| json!({}));
    sync_collect(state, pkg, &mut outer, detail, now);
    super::super::rogue_2_archive::project(state, pkg, detail, &mut outer, now);
    if mode == "NORMAL"
        && outer["collect"]["modeGrade"][mode][grade.to_string()]["state"].i64_or_zero() == 0
    {
        return Err(RuleError::bad_request("该探索难度尚未解锁"));
    }
    state.set_value(OUTER, outer)?;
    Ok(())
}

pub(in crate::rlv2) fn snapshot(state: &mut PlayerState, unlocked: Option<&Value>) -> RuleResult {
    crate::ext::ext_set(
        state,
        DEVELOPMENT,
        unlocked.cloned().unwrap_or_else(|| json!({})),
    )?;
    Ok(())
}

pub(in crate::rlv2) fn run_development(state: &mut PlayerState) -> Option<Value> {
    development::run_nodes(state, THEME)
}

pub(in crate::rlv2) fn display(pkg: &Package, unlocked: Option<&Value>, id: &str) -> i64 {
    development::theme_display_total(pkg, THEME, unlocked, id)
}

pub(crate) fn sample_efficiency(pkg: &Package, outer: &Value) -> i64 {
    100 + display(pkg, outer.pointer("/buff/unlocked"), "display_grow_point")
}

pub(in crate::rlv2) fn perfect_battle_shield(
    state: &mut PlayerState,
    pkg: &Package,
    property: &mut Value,
    earn: &mut Value,
    hp: i64,
) {
    let unlocked = run_development(state);
    let shield = native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::PerfectShield, Some(hp));
    if shield > 0 {
        increment(&mut property["shield"], shield);
        increment(&mut earn["shield"], shield);
    }
}

pub(in crate::rlv2) fn record_squad(state: &mut PlayerState, squad: &Value) -> RuleResult {
    let Some(current) = state
        .get(&["rlv2", "current"])
        .filter(|current| current["game"]["theme"].as_str() == Some(THEME))
    else {
        return Ok(());
    };
    let ids = super::super::rogue_5_mechanics::squad_members(squad);
    let chars: Vec<_> = ids.iter()
        .filter_map(|id| common::member_form_id(&current["troop"]["chars"][id]))
        .collect();
    crate::ext::ext_set(state, &["rlv2", "battle", "caerulaArchiveSquad"], json!(chars))?;
    Ok(())
}

pub(in crate::rlv2) fn opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    init: &Record<'_>,
    unlocked: Option<&Value>,
    now: i64,
) -> RuleResult<Vec<Value>> {
    snapshot(state, unlocked)?;
    let player = &mut current["player"];
    for (kind, property) in [
        ("display_gold", "gold"),
        ("display_squad_capacity", "capacity"),
    ] {
        add_property_i64(player, property, display(pkg, unlocked, kind));
    }
    let hp = display(pkg, unlocked, "display_hp");
    add_hp(player, "current", hp);
    add_hp(player, "max", hp);
    let keys = display(pkg, unlocked, "display_key_point") + init.require_i64("InitialKey")?;
    consumable_add(current, "rogue_2_key", keys);
    super::super::rogue_2_difficulty::opening(state, pkg, current, now)
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    current: &Value,
    brief: &Value,
    success: bool,
    now: i64,
) -> RuleResult {
    let detail = common::theme_detail(pkg, THEME)?;
    let mode = current["game"]["mode"].str_or_empty();
    let zone = current["player"]["cursor"]["zone"].i64_or_zero();
    if matches!(mode, "EASY" | "NORMAL") && zone > 0 {
        let zone = if zone == 7 {
            crate::ext::ext_get(state, &["rlv2", "portal", "hidden", "7"])
                .and_then(|origin| origin["returnZone"].as_i64())
                .unwrap_or(0)
        } else {
            zone
        };
        crate::ext::ext_set_i64(
            state,
            &["rlv2", "progress", THEME, "lastExplorationZone"],
            zone,
        )?;
    }
    if mode == "NORMAL" {
        if zone > 0 {
            outer["collect"]["mode"]["MONTH_TEAM"] = json!({"state":1,"progress":[0,1]});
        }
        common::settle_standard_bands(state, pkg, THEME, outer, current, brief, success);
        super::super::rogue_2_archive::settle(state, pkg, &detail, current, brief, success, now)?;
    }
    sync_collect(state, pkg, outer, &detail, now);
    super::super::rogue_2_archive::project(state, pkg, &detail, outer, now);
    Ok(())
}

pub(in crate::rlv2) fn support_available(state: &mut PlayerState, record: &Value) -> bool {
    crate::ext::ext_get_i64(state, &["rlv2", "progress", THEME, "lastExplorationZone"])
        .map_or_else(|| has_reached_zone3(record), |zone| zone >= 3)
}

pub fn best_normal_grade(outer: &Value, counts: &ExplorationCounts) -> Option<i64> {
    common::completed_grade(outer, "ro2_ending_", counts)
}
