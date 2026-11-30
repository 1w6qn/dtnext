//! 模组（uniequip）三个端点：解锁 / 升级 / 装备。
//!
//! 配置与形态归属以客户端 C# `UniEquipData` 和官方内容表为准：
//! - 解锁：`UnlockEvolvePhase` / `UnlockLevel` / `UnlockFavors[1]` 门槛 + 任务完成度 + `ItemCost[1]` 材料；
//! - 升级：目标等级高于当前、不超过 `ItemCost` 的最大档位、按目标档校验 `UnlockFavors`，并累计
//!   `ItemCost[old+1..=target]` 的材料；
//! - 装备：模组已解锁才可写入 `currentEquip`；
//! - 模组同时绑定 `CharId` 本体和 `TmplId` 形态；基础形态的空 `TmplId` 归一为本体 ID。
//!   只操作已可用的合法模板，不在装备操作中创建模板；保留存档已有的 `tmpl.<baseCharId>` 布局。
//!
//! 模组解锁任务的战斗进度推进（参考实现的 `EquipmentMissionManager.onBattleWin`）不在本模块：
//! 这里只按存档已有 `equipment.missions[missionId].value/target` 判断任务是否完成，未完成一律拒绝。

use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::char_ops::{
    char_i64, char_id_of, char_key, char_object, costs_affordable, pay_costs, set_char_value,
    template_unlocked, CharCostItem,
};
use crate::RuleError;

const UNIEQUIP_TABLE: &str = "uniequip_table";
const EQUIP_DICT_CONTAINER: &str = "EquipDict";
const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
const CHAR_PATCH_TABLE: &str = "char_patch_table";

/// 模组端点结果（与 `char_ops::CharOutcome` 同形：changed 决定是否写 delta，result 回包字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipOutcome {
    pub changed: bool,
    /// 业务结果字段（解锁/升级回包 `result`；0 = 成功）。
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

/// 一件内容包里的模组配置（只保留端点用到的字段）。
#[derive(Debug, Clone)]
struct EquipDef {
    #[allow(dead_code)]
    equip_id: String,
    char_id: String,
    template_id: Option<String>,
    unlock_phase: i64,
    unlock_level: i64,
    missions: Vec<String>,
    favors: BTreeMap<i64, i64>,
    costs: BTreeMap<i64, Vec<CharCostItem>>,
    max_level: i64,
}

/// 从 `uniequip_table.EquipDict` 读一个模组配置；记录缺失 / 缺 `CharId` 返回 None。
fn load_equip(package: &Package, equip_id: &str) -> Option<EquipDef> {
    let record = package.record(UNIEQUIP_TABLE, EQUIP_DICT_CONTAINER, equip_id)?;
    let char_id = record.str("CharId")?.to_string();
    let mut missions = Vec::new();
    if let Some(list) = record.list("MissionList") {
        for index in 0..list.len() {
            if let Some(id) = list.str(index) {
                missions.push(id.to_string());
            }
        }
    }
    let mut favors = BTreeMap::new();
    if let Some(list) = record.list("UnlockFavors") {
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else {
                continue;
            };
            let Some(key) = entry.str("Key") else {
                continue;
            };
            let Ok(level) = key.parse::<i64>() else {
                continue;
            };
            if let Some(need) = entry.i64("Value") {
                favors.insert(level, need);
            }
        }
    }
    let mut costs: BTreeMap<i64, Vec<CharCostItem>> = BTreeMap::new();
    if let Some(list) = record.list("ItemCost") {
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else {
                continue;
            };
            let Some(level) = entry.i64("Key") else {
                continue;
            };
            let Some(items) = entry.list("Value") else {
                continue;
            };
            let mut merged: Vec<CharCostItem> = Vec::new();
            for item_index in 0..items.len() {
                let Some(bundle) = items.table(item_index) else {
                    continue;
                };
                let id = bundle.str("Id").unwrap_or_default().to_string();
                if id.is_empty() {
                    continue;
                }
                let ty = package
                    .enum_name(ITEM_TYPE_ENUM, bundle.i64("Type").unwrap_or(0))
                    .unwrap_or("MATERIAL")
                    .to_string();
                let count = bundle.i64("Count").unwrap_or(0);
                if count <= 0 {
                    continue;
                }
                match merged
                    .iter_mut()
                    .find(|cost| cost.id == id && cost.ty == ty)
                {
                    Some(cost) => cost.count += count,
                    None => merged.push(CharCostItem { id, ty, count }),
                }
            }
            costs.insert(level, merged);
        }
    }
    let max_level = costs.keys().copied().max().unwrap_or(1).max(1);
    Some(EquipDef {
        equip_id: equip_id.to_string(),
        char_id,
        template_id: record
            .str("TmplId")
            .filter(|id| !id.is_empty())
            .map(str::to_string),
        unlock_phase: record.i64("UnlockEvolvePhase").unwrap_or(0),
        unlock_level: record.i64("UnlockLevel").unwrap_or(0),
        missions,
        favors,
        costs,
        max_level,
    })
}

/// 解锁 / 升级条件：精英化阶段、等级、以及该档位要求的信赖点（`UnlockFavors` 缺省 = 不要求）。
fn condition_ok(def: &EquipDef, char: &Map<String, Value>, level: i64) -> bool {
    let phase = char_i64(char, "evolvePhase").unwrap_or(0);
    let char_level = char_i64(char, "level").unwrap_or(0);
    // 被动信赖按小数点数累计；读取为整数会把合法的非整数信赖误判为 0。
    let favor = char
        .get("favorPoint")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    if phase < def.unlock_phase || char_level < def.unlock_level {
        return false;
    }
    def.favors
        .get(&level)
        .map(|need| favor >= *need as f64)
        .unwrap_or(true)
}

/// 解锁任务是否全部完成（读取 `equipment.missions[id].value/target`；缺 target 视为未完成）。
fn missions_completed(state: &mut PlayerState, missions: &[String]) -> bool {
    for id in missions {
        let value = state
            .get_i64(&["equipment", "missions", id.as_str(), "value"])
            .unwrap_or(0);
        let target = state
            .get_i64(&["equipment", "missions", id.as_str(), "target"])
            .unwrap_or(0);
        if target <= 0 || value < target {
            return false;
        }
    }
    true
}

/// 操作目标：保留基础形态所在的本体或 `tmpl[charId]`；其他形态必须是已有模板。
struct Target {
    /// 目标对象的可变拷贝（基础形态是整份干员对象，模板是模板条目）。
    node: Map<String, Value>,
    template_id: Option<String>,
}

fn resolve_target(
    state: &mut PlayerState,
    package: &Package,
    def: &EquipDef,
    char: &Map<String, Value>,
    template_id: Option<&str>,
) -> Option<Target> {
    let char_id = char_id_of(char)?;
    if def.char_id != char_id {
        return None;
    }
    // 请求未指定形态时仍表示基础形态，不隐式切到 currentTmpl。
    let template = template_id
        .filter(|id| !id.is_empty())
        .unwrap_or(char_id.as_str());
    let equip_template = def.template_id.as_deref().unwrap_or(def.char_id.as_str());
    if template != equip_template {
        return None;
    }
    let stored_template = char
        .get("tmpl")
        .and_then(Value::as_object)
        .and_then(|templates| templates.get(template))
        .and_then(Value::as_object);
    if template == char_id {
        // 官方模板干员的基础职业也可能存在 tmpl[charId]，不能另写一份本体 equip。
        return Some(match stored_template {
            Some(node) => Target {
                node: node.clone(),
                template_id: Some(template.to_string()),
            },
            None => Target {
                node: char.clone(),
                template_id: None,
            },
        });
    }
    let patch = package.record(CHAR_PATCH_TABLE, "Infos", &char_id)?;
    let legal = patch
        .list("TmplIds")
        .map(|templates| (0..templates.len()).any(|index| templates.str(index) == Some(template)))
        .unwrap_or(false);
    if !legal || !template_unlocked(state, package, template) {
        return None;
    }
    Some(Target {
        node: stored_template?.clone(),
        template_id: Some(template.to_string()),
    })
}

/// 把目标对象写回状态；返回是否真的产生写入。基础形态只写 equip / currentEquip 两个字段。
fn write_target(
    state: &mut PlayerState,
    char_inst_id: i64,
    target: &Target,
) -> Result<bool, RuleError> {
    let key = char_key(char_inst_id);
    let current = state
        .get(&["troop", "chars", key.as_str()])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    if let Some(template) = target.template_id.as_deref() {
        let mut tmpls = current
            .get("tmpl")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let next = Value::Object(target.node.clone());
        if tmpls.get(template) == Some(&next) {
            return Ok(false);
        }
        tmpls.insert(template.to_string(), next);
        return Ok(state.set_value(
            &["troop", "chars", key.as_str(), "tmpl"],
            Value::Object(tmpls),
        )?);
    }
    let mut changed = false;
    if current.get("equip") != target.node.get("equip") {
        changed |= set_char_value(
            state,
            char_inst_id,
            "equip",
            target.node.get("equip").cloned().unwrap_or(Value::Null),
        )?;
    }
    if current.get("currentEquip") != target.node.get("currentEquip") {
        changed |= set_char_value(
            state,
            char_inst_id,
            "currentEquip",
            target
                .node
                .get("currentEquip")
                .cloned()
                .unwrap_or(Value::Null),
        )?;
    }
    Ok(changed)
}

/// 读取目标对象里的模组条目（缺失 / 非对象时返回默认占位 `{hide:1,locked:1,level:1}`）。
fn equip_entry(node: &Map<String, Value>, equip_id: &str) -> Map<String, Value> {
    node.get("equip")
        .and_then(Value::as_object)
        .and_then(|equip| equip.get(equip_id))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_else(|| {
            let mut entry = Map::new();
            entry.insert("hide".to_string(), json!(1));
            entry.insert("locked".to_string(), json!(1));
            entry.insert("level".to_string(), json!(1));
            entry
        })
}

/// 把模组条目写回目标对象的 `equip` 字典。
fn put_equip_entry(node: &mut Map<String, Value>, equip_id: &str, entry: Map<String, Value>) {
    let mut equip = node
        .get("equip")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    equip.insert(equip_id.to_string(), Value::Object(entry));
    node.insert("equip".to_string(), Value::Object(equip));
}

/// 合并多档材料（按 id + 类型聚合）。
fn merge_level_costs(def: &EquipDef, from_level: i64, target_level: i64) -> Vec<CharCostItem> {
    let mut merged: Vec<CharCostItem> = Vec::new();
    for level in (from_level + 1)..=target_level {
        let Some(costs) = def.costs.get(&level) else {
            continue;
        };
        for cost in costs {
            match merged
                .iter_mut()
                .find(|item| item.id == cost.id && item.ty == cost.ty)
            {
                Some(item) => item.count += cost.count,
                None => merged.push(cost.clone()),
            }
        }
    }
    merged
}

/// /charBuild/unlockEquipment：解锁模组（条件 + 任务 + 材料）。
pub fn unlock_equipment(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    template_id: Option<&str>,
    equip_id: &str,
) -> Result<EquipOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验模组表"));
    };
    if equip_id.is_empty() {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let Some(def) = load_equip(package, equip_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    if crate::special_operator::is_special_operator(package, &def.char_id) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let Some(target) = resolve_target(state, package, &def, &char, template_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    if !condition_ok(&def, &char, 1) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let mut node = target.node.clone();
    let mut entry = equip_entry(&node, equip_id);
    if entry.get("locked").and_then(Value::as_i64).unwrap_or(1) == 0 {
        return Ok(EquipOutcome::unchanged(char_inst_id));
    }
    if !missions_completed(state, &def.missions) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let costs = def.costs.get(&1).cloned().unwrap_or_default();
    if !costs_affordable(state, &costs) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    entry.insert("hide".to_string(), json!(0));
    entry.insert("locked".to_string(), json!(0));
    put_equip_entry(&mut node, equip_id, entry);
    let target = Target { node, ..target };
    write_target(state, char_inst_id, &target)?;
    pay_costs(state, package, now, &costs)?;
    for mission_id in &def.missions {
        state.remove_value_with_delta(&["equipment", "missions", mission_id.as_str()])?;
    }
    Ok(EquipOutcome::done(char_inst_id))
}

/// /charBuild/upgradeEquipment：把模组升到目标等级（逐档累计材料）。
pub fn upgrade_equipment(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    template_id: Option<&str>,
    equip_id: &str,
    target_level: i64,
) -> Result<EquipOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验模组表"));
    };
    if equip_id.is_empty() || target_level <= 0 {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let Some(def) = load_equip(package, equip_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    if crate::special_operator::is_special_operator(package, &def.char_id) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let Some(target) = resolve_target(state, package, &def, &char, template_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let mut node = target.node.clone();
    let mut entry = equip_entry(&node, equip_id);
    if entry.get("locked").and_then(Value::as_i64).unwrap_or(1) != 0 {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let old_level = entry.get("level").and_then(Value::as_i64).unwrap_or(1);
    if target_level < old_level || target_level > def.max_level {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    if target_level == old_level {
        return Ok(EquipOutcome::unchanged(char_inst_id));
    }
    if !condition_ok(&def, &char, target_level) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let costs = merge_level_costs(&def, old_level, target_level);
    if !costs_affordable(state, &costs) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    entry.insert("level".to_string(), json!(target_level));
    entry.insert("hide".to_string(), json!(0));
    put_equip_entry(&mut node, equip_id, entry);
    let target = Target { node, ..target };
    write_target(state, char_inst_id, &target)?;
    pay_costs(state, package, now, &costs)?;
    Ok(EquipOutcome::done(char_inst_id))
}

/// /charBuild/setEquipment：装备已解锁的模组（写 `currentEquip`）。
pub fn set_equipment(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    template_id: Option<&str>,
    equip_id: &str,
) -> Result<EquipOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验模组表"));
    };
    if equip_id.is_empty() {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    let Some(def) = load_equip(package, equip_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let Some(target) = resolve_target(state, package, &def, &char, template_id) else {
        return Ok(EquipOutcome::empty(char_inst_id));
    };
    let mut node = target.node.clone();
    let entry = equip_entry(&node, equip_id);
    if entry.get("locked").and_then(Value::as_i64).unwrap_or(1) != 0 {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    if node.get("currentEquip").and_then(Value::as_str) == Some(equip_id) {
        return Ok(EquipOutcome::empty(char_inst_id));
    }
    node.insert(
        "currentEquip".to_string(),
        Value::String(equip_id.to_string()),
    );
    let target = Target { node, ..target };
    write_target(state, char_inst_id, &target)?;
    Ok(EquipOutcome::done(char_inst_id))
}
