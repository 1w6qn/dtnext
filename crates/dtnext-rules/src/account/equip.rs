pub(crate) use dtnext_rules_core::equipment as catalog;

use std::collections::BTreeMap;

use catalog::EquipInfo;

use dtnext_data::record::strings;
use dtnext_data::{Package, Record};
use dtnext_rules_core::character::{
    char_i64, char_object, cost_items, costs_affordable, pay_costs, set_profile_value,
    template_unlocked, CharCostItem, CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER,
};
use dtnext_rules_core::special_operator::is_special_operator;
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::char_ops::merge_costs;
use crate::RuleError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipOutcome {
    pub changed: bool,
    pub result: i64,
    pub char_inst_id: i64,
}

impl EquipOutcome {
    fn empty(char_inst_id: i64) -> Self {
        Self {
            changed: false,
            result: 1,
            char_inst_id,
        }
    }

    fn unchanged(char_inst_id: i64) -> Self {
        Self { changed: false, result: 0, char_inst_id }
    }

    fn done(char_inst_id: i64) -> Self {
        Self {
            changed: true,
            result: 0,
            char_inst_id,
        }
    }
}

struct EquipDef<'a> {
    info: EquipInfo<'a>,
    missions: Vec<&'a str>,
    favors: BTreeMap<i64, i64>,
    costs: BTreeMap<i64, Vec<CharCostItem>>,
    max_level: i64,
}

fn equip_def<'a>(package: &'a Package, info: EquipInfo<'a>, record: Record<'a>) -> EquipDef<'a> {
    let missions = strings(record.list("MissionList")).collect();
    let favors = record
        .records("UnlockFavors")
        .filter_map(|row| Some((row.str("Key")?.parse().ok()?, row.i64("Value")?)))
        .collect();
    let mut costs = BTreeMap::new();
    for row in record.records("ItemCost") {
        let (Some(level), Some(items)) = (row.i64("Key"), row.list("Value")) else {
            continue;
        };
        let mut merged = Vec::new();
        merge_costs(
            &mut merged,
            cost_items(package, items).filter(|item| !item.id.is_empty()),
        );
        costs.insert(level, merged);
    }
    let max_level = costs.keys().next_back().copied().unwrap_or(1).max(1);
    EquipDef { info, missions, favors, costs, max_level }
}

fn condition_ok(def: &EquipDef<'_>, char: &Map<String, Value>, level: i64) -> bool {
    let phase = char_i64(char, "evolvePhase").unwrap_or(0);
    let char_level = char_i64(char, "level").unwrap_or(0);
    // 被动信赖按小数点数累计，读取为整数会把非整数信赖误判为 0。
    let favor = char.get("favorPoint").and_then(Value::as_f64).unwrap_or(0.0);
    phase >= def.info.unlock_phase
        && char_level >= def.info.unlock_level
        && def.favors.get(&level).is_none_or(|need| favor >= *need as f64)
}

fn missions_completed(state: &mut PlayerState, missions: &[&str]) -> bool {
    missions.iter().all(|&id| {
        state.get_i64(&["equipment", "missions", id, "target"]).is_some_and(|target| {
            target > 0 && state.get_i64(&["equipment", "missions", id, "value"])
                .is_some_and(|value| value >= target)
        })
    })
}

fn resolve_target<'a>(
    state: &mut PlayerState,
    package: &Package,
    info: &EquipInfo<'a>,
    operator: &'a Map<String, Value>,
    template_id: Option<&str>,
) -> Option<(&'a Map<String, Value>, Option<&'a str>)> {
    let base = operator.get("charId")?.as_str()?;
    // 请求未指定形态时仍表示基础形态，不隐式切到 currentTmpl。
    let template = info.template_id;
    if base != info.char_id || template_id.filter(|id| !id.is_empty()).unwrap_or(base) != template {
        return None;
    }
    let profile = operator.get("tmpl")
        .and_then(|profiles| profiles.get(template))
        .and_then(Value::as_object);
    if template == base {
        // 基础职业也可能保存在 tmpl[charId]。
        return Some(match profile {
            Some(profile) => (profile, Some(template)),
            None => (operator, None),
        });
    }
    let patch = package.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, base)?;
    if !strings(patch.list("TmplIds")).any(|id| id == template)
        || !template_unlocked(state, package, template)
    {
        return None;
    }
    Some((profile?, Some(template)))
}

fn equip_entry<'a>(profile: &'a Map<String, Value>, equip_id: &str) -> Option<&'a Map<String, Value>> {
    profile.get("equip")?.get(equip_id)?.as_object()
}

fn merge_level_costs(def: &EquipDef<'_>, from_level: i64, target_level: i64) -> Vec<CharCostItem> {
    let mut merged = Vec::new();
    for (_, costs) in def.costs.range((from_level + 1)..=target_level) {
        merge_costs(&mut merged, costs.iter().cloned());
    }
    merged
}

enum EquipAction {
    Unlock { now: i64 },
    Upgrade { now: i64, level: i64 },
    Select,
}

fn apply_equipment(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    template_id: Option<&str>,
    equip_id: &str,
    action: EquipAction,
) -> Result<EquipOutcome, RuleError> {
    let package = package.ok_or_else(|| RuleError::internal("内容包缺失，无法校验模组表"))?;
    let Some((info, record)) = catalog::lookup(package, equip_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let Some(operator) = char_object(state, char_inst_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let Some((profile, template)) = resolve_target(state, package, &info, &operator, template_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let entry = equip_entry(profile, equip_id);
    let unlocked = entry.and_then(|entry| char_i64(entry, "locked")) == Some(0);
    let (now, target_level) = match action {
        EquipAction::Unlock { now } => (now, None),
        EquipAction::Upgrade { now, level } => (now, Some(level)),
        EquipAction::Select => {
            if !unlocked || profile.get("currentEquip").and_then(Value::as_str) == Some(equip_id) {
                return Ok(EquipOutcome::empty(char_inst_id));
            }
            set_profile_value(
                state, char_inst_id, &operator, template, "currentEquip", Value::from(equip_id),
            )?;
            return Ok(EquipOutcome::done(char_inst_id));
        }
    };
    if is_special_operator(package, info.char_id) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let mut def = equip_def(package, info, record);
    let mut entry = entry.cloned().unwrap_or_default();
    let costs = if let Some(level) = target_level {
        let current = char_i64(&entry, "level").unwrap_or(1);
        if !unlocked || level < 1 || level < current || level > def.max_level {
            return Ok(EquipOutcome::empty(char_inst_id));
        }
        if level == current {
            return Ok(EquipOutcome::unchanged(char_inst_id));
        }
        if !condition_ok(&def, &operator, level) {
            return Ok(EquipOutcome::empty(char_inst_id));
        }
        entry.insert("level".into(), Value::from(level));
        merge_level_costs(&def, current, level)
    } else {
        if !condition_ok(&def, &operator, 1) {
            return Ok(EquipOutcome::empty(char_inst_id));
        }
        if unlocked {
            return Ok(EquipOutcome::unchanged(char_inst_id));
        }
        if !missions_completed(state, &def.missions) {
            return Ok(EquipOutcome::empty(char_inst_id));
        }
        entry.insert("locked".into(), Value::from(0));
        entry.entry("level").or_insert(Value::from(1));
        def.costs.remove(&1).unwrap_or_default()
    };
    if !costs_affordable(state, &costs) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    entry.insert("hide".into(), Value::from(0));
    let mut equip = profile.get("equip").and_then(Value::as_object).cloned().unwrap_or_default();
    equip.insert(equip_id.to_owned(), Value::Object(entry));
    set_profile_value(state, char_inst_id, &operator, template, "equip", Value::Object(equip))?;
    pay_costs(state, package, now, &costs)?;
    if target_level.is_none() {
        for id in def.missions {
            state.remove_value_with_delta(&["equipment", "missions", id])?;
        }
    }
    Ok(EquipOutcome::done(char_inst_id))
}

pub fn unlock_equipment(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    template_id: Option<&str>,
    equip_id: &str,
) -> Result<EquipOutcome, RuleError> {
    apply_equipment(
        state, package, char_inst_id, template_id, equip_id, EquipAction::Unlock { now },
    )
}

pub fn upgrade_equipment(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    template_id: Option<&str>,
    equip_id: &str,
    target_level: i64,
) -> Result<EquipOutcome, RuleError> {
    apply_equipment(
        state, package, char_inst_id, template_id, equip_id,
        EquipAction::Upgrade { now, level: target_level },
    )
}

pub fn set_equipment(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    template_id: Option<&str>,
    equip_id: &str,
) -> Result<EquipOutcome, RuleError> {
    apply_equipment(
        state, package, char_inst_id, template_id, equip_id, EquipAction::Select,
    )
}

pub(crate) fn upgrade_targets(
    state: &mut PlayerState,
    package: &Package,
    operator: &Map<String, Value>,
    active: &str,
) -> Vec<(String, i64, Vec<CharCostItem>, Vec<String>)> {
    let Some(base) = operator.get("charId").and_then(Value::as_str) else {
        return vec![];
    };
    let mut out = Vec::new();
    for info in catalog::char_equips(package, base).into_iter().filter(|i| i.template_id == active) {
        let Some((profile, _)) = resolve_target(state, package, &info, operator, Some(active)) else {
            continue;
        };
        let Some((_, record)) = catalog::lookup(package, &info.id) else { continue };
        let entry = equip_entry(profile, &info.id);
        let locked = entry.and_then(|entry| char_i64(entry, "locked")) != Some(0);
        let current = if locked {
            0
        } else {
            entry.and_then(|entry| char_i64(entry, "level")).unwrap_or(1).max(1)
        };
        let def = equip_def(package, info, record);
        if def.costs.is_empty() || current >= def.max_level {
            continue;
        }
        let missing_missions = locked && !missions_completed(state, &def.missions);
        for level in (current + 1)..=def.max_level.min(10) {
            let mut blockers = vec![];
            if missing_missions {
                blockers.push("尚有模组解锁任务未完成".into());
            }
            if !(current + 1..=level).all(|n| condition_ok(&def, operator, n)) {
                let favor = def.favors.range((current + 1)..=level).map(|(_, n)| *n).max().unwrap_or_default();
                blockers.push(format!(
                    "需精英 {}、等级 {}、信赖点数 {}", def.info.unlock_phase, def.info.unlock_level, favor,
                ));
            }
            out.push((def.info.id.clone(), level, merge_level_costs(&def, current, level), blockers));
        }
    }
    out
}
