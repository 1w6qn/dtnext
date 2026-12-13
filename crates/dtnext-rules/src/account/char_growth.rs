//! 干员升级、精英化与直升券。业务拒绝时仍返回 2xx 和空增量。
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::char_ops::{
    char_i64, char_id_of, char_object, cost_items, costs_affordable, merge_costs, pay_costs,
    set_char_value, CharCostItem, CHARACTER_TABLE, CHARS_CONTAINER, ITEM_TYPE_ENUM,
};
use crate::equip::catalog::{char_equips, EquipInfo};
use crate::mission::collection::{record_operator, OperatorEvent};
use crate::RuleError;

pub(crate) const AMIYA_CASTER: &str = "char_002_amiya";

pub const GAME_DATA_TABLE: &str = "gamedata_const";
pub const GAME_DATA_CLASS: &str = "clz_Torappu_GameDataConsts";
pub const ITEM_TABLE: &str = "item_table";
pub const ITEMS_CONTAINER: &str = "Items";
pub const EXP_ITEMS_CONTAINER: &str = "ExpItems";
pub const GOLD_ITEM: &str = "4001";
pub const GOLD_TYPE: &str = "GOLD";
pub const VOUCHER_ELITE_II: &str = "VOUCHER_ELITE_II_";
pub const VOUCHER_LEVELMAX: &str = "VOUCHER_LEVELMAX_";
pub const VOUCHER_SPECIALLEVELMAX: &str = "VOUCHER_SKILL_SPECIALLEVELMAX_";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GrowthOutcome {
    pub changed: bool,
    /// 参与的干员实例（日志用，-1 = 无法定位）。
    pub char_inst_id: i64,
}

impl GrowthOutcome {
    fn empty(char_inst_id: i64) -> Self {
        Self {
            changed: false,
            char_inst_id,
        }
    }

    fn done(char_inst_id: i64) -> Self {
        Self {
            changed: true,
            char_inst_id,
        }
    }
}

/// 驻站干员养成改变技能前先结算旧技能；养成被拒绝时丢弃候选态。
pub fn with_building_growth(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    now: i64,
    grow: impl FnOnce(&mut PlayerState) -> Result<GrowthOutcome, RuleError>,
) -> Result<GrowthOutcome, RuleError> {
    let (Some(package), Some(clock)) = (package, crate::accrue::building_clock(state)) else {
        return grow(state);
    };
    let slots = state.object_keys(&["building", "roomSlots"]).unwrap_or_default();
    let stationed = char_inst_id > 0 && slots.iter().any(|slot| {
        state.get(&["building", "roomSlots", slot, "charInstIds"])
            .as_ref().and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|id| id.as_i64() == Some(char_inst_id)))
    });
    if !stationed {
        return grow(state);
    }
    let now = now.max(clock);
    let mut prepared = state.fork();
    crate::accrue::accrue_building_outputs_to(&mut prepared, Some(package), now)?;
    let outcome = grow(&mut prepared)?;
    if outcome.changed {
        crate::mood::recompute_char_scales_at(&mut prepared, Some(package), now)?;
        *state = prepared;
    }
    Ok(outcome)
}

/// 升级曲线（按精英阶段分行）与精英化金币表。
struct ConstMaps {
    exp: Vec<Vec<i64>>,
    gold: Vec<Vec<i64>>,
    evolve_gold: Vec<Vec<i64>>,
}

fn const_maps(package: &Package) -> Option<ConstMaps> {
    let root = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?;
    Some(ConstMaps {
        exp: root.int_lists("CharacterExpMap")?,
        gold: root.int_lists("CharacterUpgradeCostMap")?,
        evolve_gold: root.int_lists("EvolveGoldCost")?,
    })
}

fn row_value(rows: &[Vec<i64>], phase: i64, index: i64) -> Option<i64> {
    if phase < 0 || index < 0 {
        return None;
    }
    rows.get(phase as usize)?.get(index as usize).copied()
}

/// 星级索引（Rarity 枚举值，TIER_1 = 0 … TIER_6 = 5）。
fn rarity_index(package: &Package, char_id: &str) -> Option<i64> {
    let record = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    record.i64("Rarity").filter(|value| *value >= 0)
}

fn phase_max_level(package: &Package, char_id: &str, phase: i64) -> Option<i64> {
    if phase < 0 {
        return None;
    }
    let record = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let phases = record.list("Phases")?;
    phases
        .table(phase as usize)?
        .i64("MaxLevel")
        .filter(|value| *value > 0)
}

/// 某阶段精英化所需金币（EvolveGoldCost[星级][目标阶段 - 1]；-1 表示该星级无此阶段）。
fn evolve_gold(package: &Package, char_id: &str, dest_phase: i64) -> Option<i64> {
    if dest_phase < 1 {
        return None;
    }
    let rarity = rarity_index(package, char_id)?;
    let maps = const_maps(package)?;
    row_value(&maps.evolve_gold, rarity, dest_phase - 1).filter(|value| *value >= 0)
}

/// 某阶段升到下一级所需经验（CharacterExpMap[phase][level - 1]；-1 表示不存在）。
fn level_exp(maps: &ConstMaps, phase: i64, level: i64) -> Option<i64> {
    row_value(&maps.exp, phase, level - 1).filter(|value| *value >= 0)
}

fn level_gold(maps: &ConstMaps, phase: i64, level: i64) -> Option<i64> {
    row_value(&maps.gold, phase, level - 1).filter(|value| *value >= 0)
}

fn exp_item_gain(package: &Package, item_id: &str) -> Option<i64> {
    package
        .record(ITEM_TABLE, EXP_ITEMS_CONTAINER, item_id)?
        .i64("GainExp")
        .filter(|value| *value > 0)
}

fn item_type_name(package: &Package, item_id: &str) -> Option<String> {
    let record = package.record(ITEM_TABLE, ITEMS_CONTAINER, item_id)?;
    let value = record.i64("ItemType").unwrap_or(0);
    package.enum_name(ITEM_TYPE_ENUM, value).map(str::to_string)
}

/// 直升券校验：ItemType 必须是 family 前缀，且尾号 - 1 等于干员星级索引。
fn voucher_matches(package: &Package, item_id: &str, family: &str, rarity: i64) -> bool {
    let Some(ty) = item_type_name(package, item_id) else {
        return false;
    };
    let Some(rest) = ty.strip_prefix(family) else {
        return false;
    };
    rest.chars()
        .last()
        .and_then(|ch| ch.to_digit(10))
        .map(|digit| digit as i64 - 1 == rarity)
        .unwrap_or(false)
}

/// 技能官方解锁表（skillId + 解锁所需精英阶段）。
pub(crate) fn official_skills(package: &Package, char_id: &str) -> Vec<(String, i64)> {
    let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
        return Vec::new();
    };
    let Some(skills) = record.list("Skills") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..skills.len() {
        let Some(skill) = skills.table(index) else {
            continue;
        };
        let Some(skill_id) = skill.str("SkillId") else {
            continue;
        };
        let phase = skill
            .table("InitialUnlockCond")
            .or_else(|| skill.table("UnlockCond"))
            .and_then(|cond| cond.i64("Phase"))
            .unwrap_or(0)
            .max(0);
        out.push((skill_id.to_string(), phase));
    }
    out
}

/// 按内容表顺序补齐技能并更新解锁状态，保留已有专精进度。
pub(crate) fn reconcile_skills(
    state: &mut PlayerState,
    package: &Package,
    char_inst_id: i64,
    char_id: &str,
) -> Result<bool, RuleError> {
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(false);
    };
    let evolve = char_i64(&char, "evolvePhase").unwrap_or(0);
    let official = official_skills(package, char_id);
    let existing: Vec<Map<String, Value>> = char
        .get("skills")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|entry| entry.as_object().cloned())
                .collect()
        })
        .unwrap_or_default();
    let official_ids: Vec<&str> = official.iter().map(|(id, _)| id.as_str()).collect();
    let mut kept: Vec<Map<String, Value>> = existing
        .iter()
        .filter(|entry| {
            let id = entry.get("skillId").and_then(Value::as_str).unwrap_or("");
            let specialized = entry
                .get("specializeLevel")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let training = entry.get("state").and_then(Value::as_i64).unwrap_or(0);
            official_ids.contains(&id) || specialized > 0 || training == 1
        })
        .cloned()
        .collect();
    let mut ordered: Vec<Map<String, Value>> = Vec::with_capacity(official.len());
    for (skill_id, phase) in &official {
        let mut entry = kept
            .iter()
            .position(|item| item.get("skillId").and_then(Value::as_str) == Some(skill_id))
            .map(|index| kept.remove(index))
            .unwrap_or_else(|| {
                json!({
                    "skillId": skill_id,
                    "unlock": 0,
                    "state": 0,
                    "specializeLevel": 0,
                    "completeUpgradeTime": -1
                })
                .as_object()
                .cloned()
                .unwrap_or_default()
            });
        let expected = if *phase <= evolve { 1 } else { 0 };
        if entry.get("unlock").and_then(Value::as_i64) != Some(expected) {
            entry.insert("unlock".to_string(), json!(expected));
        }
        ordered.push(entry);
    }
    ordered.extend(kept);
    let new_skills = Value::Array(
        ordered
            .iter()
            .map(|item| Value::Object(item.clone()))
            .collect(),
    );
    let old_skills = char.get("skills").cloned().unwrap_or(Value::Null);
    let mut changed = false;
    if new_skills != old_skills {
        changed |= set_char_value(state, char_inst_id, "skills", new_skills)?;
    }
    let current_default = char_i64(&char, "defaultSkillIndex");
    if ordered.is_empty() {
        if current_default.is_some_and(|value| value != -1) {
            changed |= set_char_value(state, char_inst_id, "defaultSkillIndex", json!(-1))?;
        }
        return Ok(changed);
    }
    let first_unlocked = ordered
        .iter()
        .position(|item| item.get("unlock").and_then(Value::as_i64) == Some(1))
        .unwrap_or(0) as i64;
    let valid_default = current_default.is_some_and(|value| {
        value >= 0
            && (value as usize) < ordered.len()
            && ordered[value as usize]
                .get("unlock")
                .and_then(Value::as_i64)
                == Some(1)
    });
    if !valid_default {
        changed |= set_char_value(
            state,
            char_inst_id,
            "defaultSkillIndex",
            json!(first_unlocked),
        )?;
    }
    Ok(changed)
}

/// 术师阿米娅的基础模组随精二开放；在本体和首次升变的术师模板上应用同一条规则。
pub(crate) fn reconcile_amiya_caster_profile(
    profile: &mut Map<String, Value>,
    previous_selection: Option<&Value>,
    evolve: i64,
    infos: &[EquipInfo<'_>],
) -> bool {
    let mut equips = match profile.get("equip") {
        Some(Value::Object(saved)) => saved.clone(),
        None | Some(Value::Null) => Map::new(),
        _ => return false,
    };
    let is_clear = |value: Option<&Value>| {
        matches!(value, Some(value) if value.as_i64() == Some(0) || value.as_bool() == Some(false))
    };
    let is_caster = |info: &EquipInfo<'_>| {
        info.char_id == AMIYA_CASTER && info.template_id == AMIYA_CASTER
    };
    let mut basic = None;
    let mut had_visible_equip = false;
    for info in infos.iter().filter(|info| is_caster(info)) {
        if evolve < info.show_phase {
            continue;
        }
        had_visible_equip = true;
        let free = info.free_unlock();
        let Some(entry) = equips
            .entry(info.id.clone())
            .or_insert_with(|| json!({"hide": 0, "locked": i64::from(!free), "level": 1}))
            .as_object_mut()
        else {
            continue;
        };
        if !is_clear(entry.get("hide")) {
            entry.insert("hide".to_owned(), json!(0));
        }
        if free {
            if !is_clear(entry.get("locked")) {
                entry.insert("locked".to_owned(), json!(0));
            }
            basic.get_or_insert(info.id.as_str());
        }
    }
    if !had_visible_equip {
        return false;
    }

    let mut changed = false;
    if let Some(basic) = basic {
        let selected = previous_selection
            .and_then(Value::as_str)
            .filter(|id| {
                infos.iter().any(|info| {
                    is_caster(info) && info.id == *id && evolve >= info.show_phase
                }) && is_clear(equips.get(*id).and_then(|entry| entry.get("locked")))
            })
            .unwrap_or(basic);
        if profile.get("currentEquip").and_then(Value::as_str) != Some(selected) {
            profile.insert("currentEquip".to_owned(), json!(selected));
            changed = true;
        }
    }
    let equips = Value::Object(equips);
    if profile.get("equip") != Some(&equips) {
        profile.insert("equip".to_owned(), equips);
        changed = true;
    }
    changed
}

/// 精二后自动选中首个已解锁模组。
pub(crate) fn reconcile_equips(
    state: &mut PlayerState,
    char_inst_id: i64,
    char_id: &str,
    infos: &[EquipInfo<'_>],
) -> Result<bool, RuleError> {
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(false);
    };
    let evolve = char_i64(&char, "evolvePhase").unwrap_or(0);
    if char_id == AMIYA_CASTER {
        if let Some(mut templates) = char.get("tmpl").and_then(Value::as_object).cloned() {
            if let Some(base) = templates.get_mut(AMIYA_CASTER) {
                let Some(profile) = base.as_object_mut() else {
                    return Ok(false);
                };
                let previous_selection = profile.get("currentEquip").cloned();
                if !reconcile_amiya_caster_profile(
                    profile,
                    previous_selection.as_ref(),
                    evolve,
                    infos,
                ) {
                    return Ok(false);
                }
                return set_char_value(state, char_inst_id, "tmpl", Value::Object(templates));
            }
        }
        let mut profile = char.clone();
        if !reconcile_amiya_caster_profile(&mut profile, char.get("currentEquip"), evolve, infos) {
            return Ok(false);
        }
        let mut changed = false;
        for key in ["equip", "currentEquip"] {
            if let Some(value) = profile.remove(key) {
                if char.get(key) != Some(&value) {
                    changed |= set_char_value(state, char_inst_id, key, value)?;
                }
            }
        }
        return Ok(changed);
    }
    if infos.is_empty() {
        return Ok(false);
    }
    let mut equip: Map<String, Value> = char
        .get("equip")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut changed = false;
    for info in infos {
        let entry = equip
            .entry(info.id.clone())
            .or_insert_with(|| json!({ "hide": 1, "locked": 1, "level": 1 }));
        if !entry.is_object() {
            *entry = json!({ "hide": 1, "locked": 1, "level": 1 });
        }
        let target_hide = if evolve >= info.show_phase.max(0) { 0 } else { 1 };
        if entry.get("hide").and_then(Value::as_i64) != Some(target_hide) {
            entry["hide"] = json!(target_hide);
            changed = true;
        }
        let locked = entry.get("locked").and_then(Value::as_i64).unwrap_or(1);
        if locked != 0 && evolve >= info.show_phase.max(0) && info.free_unlock() {
            entry["locked"] = json!(0);
            changed = true;
        }
    }
    if changed {
        changed |= set_char_value(state, char_inst_id, "equip", Value::Object(equip.clone()))?;
    }
    if evolve >= 2 {
        let unlocked = equip
            .iter()
            .find(|(_, value)| value.get("locked").and_then(Value::as_i64) == Some(0))
            .map(|(uid, _)| uid.clone());
        if let Some(uid) = unlocked {
            let current = char
                .get("currentEquip")
                .and_then(Value::as_str)
                .map(str::to_string);
            let current_ok = current.as_deref().is_some_and(|value| {
                equip
                    .get(value)
                    .and_then(|entry| entry.get("locked"))
                    .and_then(Value::as_i64)
                    == Some(0)
            });
            if !current_ok {
                changed |= set_char_value(state, char_inst_id, "currentEquip", json!(uid))?;
            }
        }
    }
    Ok(changed)
}

#[derive(Default)]
struct UpgradeGoldQuote {
    complete: i64,
    initial_paid: Option<f64>,
    final_partial: f64,
}

impl UpgradeGoldQuote {
    fn add_progress(&mut self, gold: i64, required_exp: i64, before: i64, after: i64) {
        // The PC preview computes each edge's unit price and product in f32.
        let price = gold as f32 / required_exp as f32;
        self.initial_paid
            .get_or_insert_with(|| f64::from(price * before as f32));
        if after == required_exp {
            self.complete = self.complete.saturating_add(gold);
            self.final_partial = 0.0;
        } else {
            self.final_partial = f64::from(price * after as f32);
        }
    }

    fn charge(&self) -> i64 {
        let Some(initial) = self.initial_paid else {
            return 0;
        };
        // PC 2.8.01 CharacterLvlupViewModel._CalcTargetLevel (RVA 0x27738a0):
        // subtract the starting partial from the final partial, add full-level
        // integer costs, then apply the client epsilon and RoundToLong (+0.5, truncate).
        let quoted = (self.final_partial - initial) + self.complete as f64;
        (quoted + f64::from(0.000_01_f32) + 0.5).max(0.0) as i64
    }
}

/// /charBuild/upgradeChar：喂经验卡升级（经验/金币按阶段曲线结算）。
pub fn upgrade_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    exp_mats: &[(String, i64)],
) -> Result<GrowthOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取升级曲线"));
    };
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let Some(char_id) = char_id_of(&char) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    if crate::special_operator::is_special_operator(package, &char_id) {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    let phase = char_i64(&char, "evolvePhase").unwrap_or(0).max(0);
    let Some(max_level) = phase_max_level(package, &char_id, phase) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let Some(maps) = const_maps(package) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let mut cards: Vec<(String, i64)> = Vec::new();
    let mut exp_total = 0i64;
    for (item_id, count) in exp_mats {
        if *count <= 0 {
            return Ok(GrowthOutcome::empty(char_inst_id));
        }
        let Some(gain) = exp_item_gain(package, item_id) else {
            return Ok(GrowthOutcome::empty(char_inst_id));
        };
        let Some(added) = gain.checked_mul(*count) else {
            return Ok(GrowthOutcome::empty(char_inst_id));
        };
        let Some(total) = exp_total.checked_add(added) else {
            return Ok(GrowthOutcome::empty(char_inst_id));
        };
        exp_total = total;
        match cards.iter_mut().find(|(id, _)| id == item_id) {
            Some((_, total)) => {
                let Some(merged) = total.checked_add(*count) else {
                    return Ok(GrowthOutcome::empty(char_inst_id));
                };
                *total = merged;
            }
            None => cards.push((item_id.clone(), *count)),
        }
    }
    if exp_total == 0 {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    let mut level = char_i64(&char, "level").unwrap_or(1).max(1);
    if level > max_level {
        level = max_level;
    }
    let mut exp = char_i64(&char, "exp").unwrap_or(0).max(0);
    let mut remaining = exp_total;
    let mut gold_quote = UpgradeGoldQuote::default();
    if level >= max_level {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    while remaining > 0 && level < max_level {
        let Some(need) = level_exp(&maps, phase, level).filter(|need| *need > 0) else {
            return Ok(GrowthOutcome::empty(char_inst_id));
        };
        let Some(cost) = level_gold(&maps, phase, level) else {
            return Ok(GrowthOutcome::empty(char_inst_id));
        };
        if exp >= need {
            exp -= need;
            level += 1;
            continue;
        }
        let used = remaining.min(need - exp);
        gold_quote.add_progress(cost, need, exp, exp + used);
        exp += used;
        remaining -= used;
        if exp == need {
            exp = 0;
            level += 1;
        }
    }
    if level >= max_level {
        level = max_level;
        exp = 0;
    }
    let gold = gold_quote.charge();
    for (item_id, count) in &cards {
        if state.inventory_count(item_id) < *count {
            return Ok(GrowthOutcome::empty(char_inst_id));
        }
    }
    let have_gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
    if gold > 0 && have_gold < gold {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    let costs = cards.iter().map(|(id, count)| (id.as_str(), false, *count));
    crate::item::pay_materials(state, Some((package, now)), costs.chain([("龙门币", true, gold)]))?;
    let previous_level = char_i64(&char, "level").unwrap_or(0);
    let level_changed = level != previous_level;
    let exp_changed = exp != char_i64(&char, "exp").unwrap_or(0);
    if level_changed {
        set_char_value(state, char_inst_id, "level", json!(level))?;
    }
    if exp_changed || level_changed {
        set_char_value(state, char_inst_id, "exp", json!(exp))?;
    }
    reconcile_skills(state, package, char_inst_id, &char_id)?;
    crate::mission::on_char_upgrade(state, package, char_inst_id)?;
    let gained_exp = exp_total - remaining;
    crate::mission::mission_only::record_char_exp(state, package, now, gained_exp)?;
    crate::mission::on_collection_char_training(state, package, now, gold, gained_exp)?;
    if level_changed {
        record_operator(state, package, now, char_inst_id, OperatorEvent::Level { previous: previous_level })?;
    }
    Ok(GrowthOutcome::done(char_inst_id))
}

/// /charBuild/evolveChar：精英化（满级 + 材料/金币校验后升阶）。
pub fn evolve_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    dest_evolve_phase: i64,
) -> Result<GrowthOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法读取精英化配置"));
    };
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let Some(char_id) = char_id_of(&char) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    if crate::special_operator::is_special_operator(package, &char_id) {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    let current_phase = char_i64(&char, "evolvePhase").unwrap_or(0).max(0);
    if dest_evolve_phase <= current_phase || dest_evolve_phase < 1 {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    // 只扣目标阶段材料，跨阶段会漏扣中间阶段的费用。
    if dest_evolve_phase != current_phase + 1 {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let Some(phases) = record.list("Phases") else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    if dest_evolve_phase as usize >= phases.len() {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    let Some(phase_cap) = phases
        .table(current_phase as usize)
        .and_then(|phase| phase.i64("MaxLevel"))
        .filter(|value| *value > 0)
    else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let level = char_i64(&char, "level").unwrap_or(1);
    if level < phase_cap {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    let mut costs: Vec<CharCostItem> = Vec::new();
    if let Some(list) = phases
        .table(dest_evolve_phase as usize)
        .and_then(|phase| phase.list("EvolveCost"))
    {
        merge_costs(
            &mut costs,
            cost_items(package, list).filter(|item| !item.id.is_empty()),
        );
    }
    let Some(gold) = evolve_gold(package, &char_id, dest_evolve_phase) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    if gold > 0 {
        costs.push(CharCostItem {
            id: GOLD_ITEM.to_string(),
            ty: GOLD_TYPE.to_string(),
            count: gold,
        });
    }
    if !costs_affordable(state, &costs) {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    pay_costs(state, package, now, &costs)?;
    set_char_value(state, char_inst_id, "evolvePhase", json!(dest_evolve_phase))?;
    set_char_value(state, char_inst_id, "level", json!(1))?;
    set_char_value(state, char_inst_id, "exp", json!(0))?;
    if dest_evolve_phase >= 2 {
        set_char_value(state, char_inst_id, "skin", json!(format!("{char_id}#2")))?;
    }
    reconcile_skills(state, package, char_inst_id, &char_id)?;
    reconcile_equips(state, char_inst_id, &char_id, &char_equips(package, &char_id))?;
    crate::mission::on_evolve_char(state, package, dest_evolve_phase)?;
    crate::mission::on_collection_char_training(state, package, now, gold, 0)?;
    record_operator(state, package, now, char_inst_id, OperatorEvent::Evolve { previous: current_phase })?;
    Ok(GrowthOutcome::done(char_inst_id))
}

/// 直升券的公共准备：实例、星级、道具家族、有效期和对应库存全部通过后才返回扣费计划。
fn prepare_voucher(
    state: &mut PlayerState,
    package: &Package,
    char_inst_id: i64,
    item_id: &str,
    family: &str,
    item_inst_id: &str,
    now: i64,
) -> Option<(Map<String, Value>, String, String)> {
    let char = char_object(state, char_inst_id)?;
    let char_id = char_id_of(&char)?;
    if crate::special_operator::is_special_operator(package, &char_id) {
        return None;
    }
    let rarity = rarity_index(package, &char_id)?;
    if !voucher_matches(package, item_id, family, rarity) {
        return None;
    }
    let raw = item_inst_id;
    let mut inst_id = if raw.is_empty() {
        String::new()
    } else {
        if !raw.bytes().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        raw.parse::<i64>().ok()?.to_string()
    };
    // 发奖器的永久券使用空键；原生请求的缺省 int 实例为 0。
    if inst_id == "0" && !state.contains(&["consumable", item_id, "0"]) {
        inst_id.clear();
    }
    let count = state.get_i64(&["consumable", item_id, &inst_id, "count"])?;
    let expire_at = state
        .get_i64(&["consumable", item_id, &inst_id, "ts"])
        .unwrap_or(-1);
    if count < 1 || (expire_at > 0 && expire_at <= now) {
        return None;
    }
    Some((char, char_id, inst_id))
}

/// /charBuild/evolveCharUseItem：精二直升券（VOUCHER_ELITE_II_*）。
pub fn evolve_char_use_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    item_id: &str,
    item_inst_id: &str,
    now: i64,
) -> Result<GrowthOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验证书"));
    };
    let Some((char, char_id, inst_id)) = prepare_voucher(
        state,
        package,
        char_inst_id,
        item_id,
        VOUCHER_ELITE_II,
        item_inst_id,
        now,
    )
    else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let phase = char_i64(&char, "evolvePhase").unwrap_or(0);
    if phase >= 2 {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    crate::item::Resource::Consumable(item_id, &inst_id).debit(state, None, item_id, 1)?;
    set_char_value(state, char_inst_id, "evolvePhase", json!(2))?;
    set_char_value(state, char_inst_id, "level", json!(1))?;
    set_char_value(state, char_inst_id, "exp", json!(0))?;
    set_char_value(state, char_inst_id, "skin", json!(format!("{char_id}#2")))?;
    reconcile_skills(state, package, char_inst_id, &char_id)?;
    reconcile_equips(state, char_inst_id, &char_id, &char_equips(package, &char_id))?;
    crate::mission::on_evolve_char(state, package, 2)?;
    record_operator(state, package, now, char_inst_id, OperatorEvent::Evolve { previous: phase })?;
    Ok(GrowthOutcome::done(char_inst_id))
}

/// /charBuild/upgradeCharLevelMaxUseItem：满级直升券（VOUCHER_LEVELMAX_*）。
pub fn upgrade_char_level_max_use_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    item_id: &str,
    item_inst_id: &str,
    now: i64,
) -> Result<GrowthOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验证书"));
    };
    let Some((char, char_id, inst_id)) = prepare_voucher(
        state,
        package,
        char_inst_id,
        item_id,
        VOUCHER_LEVELMAX,
        item_inst_id,
        now,
    )
    else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let phase = char_i64(&char, "evolvePhase").unwrap_or(0).max(0);
    let Some(max_level) = phase_max_level(package, &char_id, phase) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    // 满级时客户端隐藏入口，重复请求也不能扣券。
    if char_i64(&char, "level").unwrap_or(1) >= max_level {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    crate::item::Resource::Consumable(item_id, &inst_id).debit(state, None, item_id, 1)?;
    set_char_value(state, char_inst_id, "level", json!(max_level))?;
    set_char_value(state, char_inst_id, "exp", json!(0))?;
    crate::mission::refresh_growth_counts(state, package)?;
    record_operator(state, package, now, char_inst_id, OperatorEvent::Level {
        previous: char_i64(&char, "level").unwrap_or(1),
    })?;
    Ok(GrowthOutcome::done(char_inst_id))
}

/// /charBuild/upgradeSpecializedSkillUseItem：专精直升券（VOUCHER_SKILL_SPECIALLEVELMAX_*）。
pub fn upgrade_specialized_skill_use_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    skill_index: i64,
    item_id: &str,
    item_inst_id: &str,
    now: i64,
) -> Result<GrowthOutcome, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包缺失，无法校验证书"));
    };
    let Some((char, _char_id, inst_id)) = prepare_voucher(
        state,
        package,
        char_inst_id,
        item_id,
        VOUCHER_SPECIALLEVELMAX,
        item_inst_id,
        now,
    ) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let Some((_, template, profile)) = crate::char_ops::active_profile(&char) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let mut skills = profile
        .get("skills")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if skill_index < 0 || skill_index as usize >= skills.len() {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    let Some(skill) = skills[skill_index as usize].as_object_mut() else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    if skill.get("unlock").and_then(Value::as_i64).unwrap_or(0) != 1 {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    if skill.get("state").and_then(Value::as_i64).unwrap_or(0) != 0
        || skill.get("completeUpgradeTime").and_then(Value::as_i64).unwrap_or(-1) > 0
    {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    if skill
        .get("specializeLevel")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        >= 3
    {
        return Ok(GrowthOutcome::empty(char_inst_id));
    }
    skill.insert("specializeLevel".to_string(), json!(3));
    skill.insert("state".to_string(), json!(0));
    skill.insert("completeUpgradeTime".to_string(), json!(-1));
    crate::item::Resource::Consumable(item_id, &inst_id).debit(state, None, item_id, 1)?;
    crate::char_ops::set_profile_value(
        state,
        char_inst_id,
        &char,
        template.as_deref(),
        "skills",
        Value::Array(skills.into_iter().collect()),
    )?;
    crate::mission::on_upgrade_specialization(state, package, 3)?;
    Ok(GrowthOutcome::done(char_inst_id))
}
