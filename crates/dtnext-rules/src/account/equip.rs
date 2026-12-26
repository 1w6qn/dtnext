pub(crate) use dtnext_rules_core::equipment as catalog;

use std::collections::BTreeMap;
use catalog::EquipInfo;
use dtnext_data::record::strings;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{
    char_row, cost_items, costs_affordable, pay_costs, ProfileRow,
    template_unlocked, CharCostItem, CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER,
};
use dtnext_rules_core::special_operator::is_special_operator;
use crate::char_ops::{merge_costs, UpgradeTarget};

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

fn equip_def<'a>(package: &'a Package, info: EquipInfo<'a>, record: Record<'a>) -> RuleResult<EquipDef<'a>> {
    let missions = strings(record.list("MissionList")).collect();
    let mut favors = BTreeMap::new();
    let levels = record.table_list_or_empty("UnlockFavors").or_internal("模组信赖表无效")?;
    for index in 0..levels.len() {
        let row = levels.table(index).or_internal("模组信赖档位无效")?;
        let level = row.require_str("Key")?.parse::<i64>().ok().or_internal("模组信赖等级无效")?;
        if favors.insert(level, row.require_i64("Value")?).is_some() {
            return Err(RuleError::internal("模组信赖等级重复"));
        }
    }
    let mut costs = BTreeMap::new();
    let levels = record.table_list_or_empty("ItemCost").or_internal("模组消耗表无效")?;
    for index in 0..levels.len() {
        let row = levels.table(index).or_internal("模组消耗档位无效")?;
        let level = row.require_i64("Key")?;
        let items = row.list("Value").or_internal("模组档位消耗缺失")?;
        if items.is_empty() && !record.require_bool("IsSpecialEquip")? {
            return Err(RuleError::internal("普通模组档位消耗为空"));
        }
        let mut merged = Vec::new();
        merge_costs(&mut merged, cost_items(package, items)?);
        if costs.insert(level, merged).is_some() {
            return Err(RuleError::internal("模组消耗等级重复"));
        }
    }
    if costs.keys().ne(favors.keys()) || costs.keys().copied().ne(1..=costs.len() as i64) {
        return Err(RuleError::internal("模组消耗与信赖档位不完整"));
    }
    let max_level = (costs.len() as i64).max(1);
    Ok(EquipDef { info, missions, favors, costs, max_level })
}

pub(crate) struct Equipment {
    phase: i64,
    level: i64,
    favor: f64,
    entries: Map<String, Value>,
}

impl Equipment {
    pub(crate) fn read(operator: dtnext_state::ObjectRow<'_>, profile: &ProfileRow<'_>) -> Self {
        Self {
            phase: operator.get_i64("evolvePhase").unwrap_or(0),
            level: operator.get_i64("level").unwrap_or(0),
            // 被动信赖按小数累计。
            favor: operator.get_f64("favorPoint").unwrap_or(0.0),
            entries: match profile.data.get_value("equip") {
                Some(Value::Object(entries)) => entries,
                _ => Map::new(),
            },
        }
    }

    fn meets(&self, def: &EquipDef<'_>, level: i64) -> bool {
        self.phase >= def.info.unlock_phase
            && self.level >= def.info.unlock_level
            && def.favors.get(&level).is_none_or(|need| self.favor >= *need as f64)
    }
}

fn missions_completed(state: &mut PlayerState, missions: &[&str]) -> bool {
    missions.iter().all(|&id| {
        state.get_i64(&["equipment", "missions", id, "target"]).is_some_and(|target| {
            target > 0 && state.get_i64(&["equipment", "missions", id, "value"])
                .is_some_and(|value| value >= target)
        })
    })
}

fn template_available(state: &mut PlayerState, package: &Package, base: &str, target: &str) -> bool {
    if target == base {
        return true;
    }
    let templates = package.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, base)
        .and_then(|patch| patch.list("TmplIds"));
    strings(templates).any(|id| id == target) && template_unlocked(state, package, target)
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
) -> RuleResult<EquipOutcome> {
    let package = package.or_internal("内容包缺失，无法校验模组表")?;
    let (info, record) = some_or!(catalog::lookup(package, equip_id), return Ok(EquipOutcome::empty(char_inst_id)));
    // 请求未指定形态时仍表示基础形态，不隐式切到 currentTmpl。
    let target = template_id.filter(|id| !id.is_empty()).unwrap_or(info.char_id);
    if target != info.template_id || !template_available(state, package, info.char_id, target) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let Some(operator) = char_row(state, char_inst_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let Some(profile) = ProfileRow::for_selection(operator, target).filter(|p| p.base_id == info.char_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let slot = profile.slot.to_owned_slot();
    let (now, target_level) = match action {
        EquipAction::Unlock { now } => (now, None),
        EquipAction::Upgrade { now, level } => (now, Some(level)),
        EquipAction::Select => {
            let locked = profile.data.member("equip").and_then(|m| m.member(equip_id))
                .and_then(|entry| entry.get_i64("locked"));
            if locked != Some(0) || profile.data.get_str("currentEquip").as_deref() == Some(equip_id) {
                return Ok(EquipOutcome::empty(char_inst_id));
            }
            slot.select_equip(state, char_inst_id, equip_id)?;
            return Ok(EquipOutcome::done(char_inst_id));
        }
    };
    if is_special_operator(package, info.char_id) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let mut equipment = Equipment::read(operator, &profile);
    let mut def = equip_def(package, info, record)?;
    let entry = equipment.entries.field_object(equip_id);
    let unlocked = entry.and_then(|row| row.field_i64("locked")) == Some(0);
    let costs = if let Some(level) = target_level {
        let current = entry.and_then(|row| row.field_i64("level")).unwrap_or(1);
        if !unlocked || level < 1 || level < current || level > def.max_level {
            return Ok(EquipOutcome::empty(char_inst_id));
        }
        if level == current {
            return Ok(EquipOutcome::unchanged(char_inst_id));
        }
        if !equipment.meets(&def, level) {
            return Ok(EquipOutcome::empty(char_inst_id));
        }
        merge_level_costs(&def, current, level)
    } else {
        if !equipment.meets(&def, 1) {
            return Ok(EquipOutcome::empty(char_inst_id));
        }
        if unlocked {
            return Ok(EquipOutcome::unchanged(char_inst_id));
        }
        if !missions_completed(state, &def.missions) {
            return Ok(EquipOutcome::empty(char_inst_id));
        }
        if def.costs.is_empty() {
            Vec::new()
        } else {
            def.costs.remove(&1).or_internal("缺少模组解锁消耗")?
        }
    };
    if !costs_affordable(state, &costs) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let entry = equipment.entries.entry(equip_id).or_insert(Value::Null);
    if !entry.is_object() {
        *entry = json!({});
    }
    if let Some(level) = target_level {
        entry["level"] = level.into();
    } else {
        entry["locked"] = 0.into();
        if entry.get("level").is_none() {
            entry["level"] = 1.into();
        }
    }
    entry["hide"] = 0.into();
    slot.set_equips(state, char_inst_id, equipment.entries)?;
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
) -> RuleResult<EquipOutcome> {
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
) -> RuleResult<EquipOutcome> {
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
) -> RuleResult<EquipOutcome> {
    apply_equipment(
        state, package, char_inst_id, template_id, equip_id, EquipAction::Select,
    )
}

pub(crate) fn upgrade_targets(
    state: &mut PlayerState,
    package: &Package,
    base: &str,
    active: &str,
    equipment: &Equipment,
) -> Vec<UpgradeTarget> {
    if !template_available(state, package, base, active) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (info, record) in catalog::equip_records(package, base).filter(|(info, _)| info.template_id == active) {
        let entry = equipment.entries.field_object(&info.id);
        let locked = entry.and_then(|entry| entry.field_i64("locked")) != Some(0);
        let current = if locked {
            0
        } else {
            entry.and_then(|entry| entry.field_i64("level")).unwrap_or(1).max(1)
        };
        let Ok(def) = equip_def(package, info, record) else { continue };
        if def.costs.is_empty() || current >= def.max_level {
            continue;
        }
        let missing_missions = locked && !missions_completed(state, &def.missions);
        for level in (current + 1)..=def.max_level.min(10) {
            let mut blockers = vec![];
            if missing_missions {
                blockers.push("尚有模组解锁任务未完成".into());
            }
            if !(current + 1..=level).all(|n| equipment.meets(&def, n)) {
                let favor = def.favors.range((current + 1)..=level).map(|(_, n)| *n).max().unwrap_or_default();
                blockers.push(format!(
                    "需精英 {}、等级 {}、信赖点数 {}", def.info.unlock_phase, def.info.unlock_level, favor,
                ));
            }
            out.push(UpgradeTarget {
                id: def.info.id.clone(), level, costs: merge_level_costs(&def, current, level), blockers,
            });
        }
    }
    out
}
