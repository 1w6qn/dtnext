// 客户端要求业务拒绝也返回 2xx 和空增量。
use dtnext_rules_core::prelude::*;
pub use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::character::{
    official_skills, char_i64, char_id_of, char_object, cost_items, costs_affordable, pay_costs,
    set_char_value, CharCostItem, CHARACTER_TABLE, CHARS_CONTAINER,
};
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::special_operator::is_special_operator;
use crate::progression::account::{record_char_growth, CharGrowth};
use crate::char_ops::merge_costs;
use crate::equip::catalog::{char_equips, EquipInfo};

pub(crate) const AMIYA_CASTER: &str = "char_002_amiya";

pub use dtnext_rules_core::tables::{ITEM_TABLE, ITEMS_CONTAINER};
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
        Self { changed: false, char_inst_id }
    }

    fn done(char_inst_id: i64) -> Self {
        Self { changed: true, char_inst_id }
    }
}

/// 驻站干员养成改变技能前先结算旧技能；养成被拒绝时丢弃候选态。
pub fn with_building_growth(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    now: i64,
    grow: impl FnOnce(&mut PlayerState) -> RuleResult<GrowthOutcome>,
) -> RuleResult<GrowthOutcome> {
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

fn evolve_gold(package: &Package, char_id: &str, dest_phase: i64) -> Option<i64> {
    if dest_phase < 1 {
        return None;
    }
    let rarity = rarity_index(package, char_id)?;
    let maps = const_maps(package)?;
    row_value(&maps.evolve_gold, rarity, dest_phase - 1).filter(|value| *value >= 0)
}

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
    let value = record.i64_or_zero("ItemType");
    package.enum_name(ITEM_TYPE_ENUM, value).map(str::to_string)
}

fn voucher_matches(package: &Package, item_id: &str, family: &str, rarity: i64) -> bool {
    let Some(ty) = item_type_name(package, item_id) else {
        return false;
    };
    let Some(rest) = ty.strip_prefix(family) else {
        return false;
    };
    rest.chars()
        .last()
        .and_then(|ch| ch.to_digit(10)).is_some_and(|digit| digit as i64 - 1 == rarity)
}

pub(crate) fn reconcile_skills(
    state: &mut PlayerState,
    package: &Package,
    char_inst_id: i64,
    char_id: &str,
) -> RuleResult<bool> {
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(false);
    };
    let evolve = char_i64(&char, "evolvePhase").unwrap_or(0);
    let official = official_skills(package, char_id);
    let existing: Vec<Map<String, Value>> = char.field_array("skills")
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
            let id = entry.field_str("skillId").unwrap_or("");
            let specialized = entry.field_i64("specializeLevel")
                .unwrap_or(0);
            let training = entry.field_i64("state").unwrap_or(0);
            official_ids.contains(&id) || specialized > 0 || training == 1
        })
        .cloned()
        .collect();
    let mut ordered: Vec<Map<String, Value>> = Vec::with_capacity(official.len());
    for (skill_id, phase) in &official {
        let mut entry = kept
            .iter()
            .position(|item| item.field_str("skillId") == Some(skill_id))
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
        if entry.field_i64("unlock") != Some(expected) {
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
        .position(|item| item.field_i64("unlock") == Some(1))
        .unwrap_or(0) as i64;
    let valid_default = current_default.is_some_and(|value| {
        value >= 0
            && (value as usize) < ordered.len()
            && ordered[value as usize].field_i64("unlock")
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
        if profile.field_str("currentEquip") != Some(selected) {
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

pub(crate) fn reconcile_equips(
    state: &mut PlayerState,
    char_inst_id: i64,
    char_id: &str,
    infos: &[EquipInfo<'_>],
) -> RuleResult<bool> {
    let Some(char) = char_object(state, char_inst_id) else {
        return Ok(false);
    };
    let evolve = char_i64(&char, "evolvePhase").unwrap_or(0);
    if char_id == AMIYA_CASTER {
        if let Some(mut templates) = char.field_object("tmpl").cloned() {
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
    let mut equip: Map<String, Value> = char.field_object("equip")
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
        if entry.field_i64("hide") != Some(target_hide) {
            entry["hide"] = json!(target_hide);
            changed = true;
        }
        let locked = entry.field_i64("locked").unwrap_or(1);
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
            .find(|(_, value)| value.field_i64("locked") == Some(0))
            .map(|(uid, _)| uid.clone());
        if let Some(uid) = unlocked {
            let current = char.field_str("currentEquip")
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
        // 与 PC 2.8.01 的 CharacterLvlupViewModel._CalcTargetLevel 保持相同的运算顺序和舍入误差。
        let quoted = (self.final_partial - initial) + self.complete as f64;
        (quoted + f64::from(0.000_01_f32) + 0.5).max(0.0) as i64
    }
}

pub(crate) fn trainable_char(
    state: &mut PlayerState, package: &Package, inst: i64,
) -> Option<(Map<String, Value>, String)> {
    let char = char_object(state, inst)?;
    let id = char_id_of(&char)?;
    (!is_special_operator(package, &id)).then_some((char, id))
}

struct TrainingPlan {
    char_id: String,
    cards: Vec<(String, i64)>,
    gold: i64,
    level: i64,
    exp: i64,
    previous_level: i64,
    previous_exp: i64,
    used: i64,
}

fn training_plan(
    state: &mut PlayerState, package: &Package, inst: i64, exp_mats: &[(String, i64)],
) -> Option<TrainingPlan> {
    let (char, char_id) = trainable_char(state, package, inst)?;
    let phase = char.field_i64("evolvePhase").unwrap_or(0).max(0);
    let max_level = phase_max_level(package, &char_id, phase)?;
    let maps = const_maps(package)?;
    let mut cards: Vec<(String, i64)> = Vec::new();
    let mut exp_total = 0i64;
    for (item_id, count) in exp_mats {
        if *count <= 0 {
            return None;
        }
        let gain = exp_item_gain(package, item_id)?;
        exp_total = exp_total.checked_add(gain.checked_mul(*count)?)?;
        if let Some((_, total)) = cards.iter_mut().find(|(id, _)| id == item_id) {
            *total = total.checked_add(*count)?;
        } else {
            cards.push((item_id.clone(), *count));
        }
    }
    let previous_level = char.field_i64("level").unwrap_or(0);
    let previous_exp = char.field_i64("exp").unwrap_or(0);
    let mut level = previous_level.max(1);
    if exp_total == 0 || level >= max_level {
        return None;
    }
    let mut exp = previous_exp.max(0);
    let mut remaining = exp_total;
    let mut gold_quote = UpgradeGoldQuote::default();
    while remaining > 0 && level < max_level {
        let need = level_exp(&maps, phase, level).filter(|need| *need > 0)?;
        let cost = level_gold(&maps, phase, level)?;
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
    if cards.iter().any(|(id, count)| state.inventory_count(id) < *count) {
        return None;
    }
    let have_gold = state.get_i64_or_zero(&["status", "gold"]);
    if gold > 0 && have_gold < gold {
        return None;
    }
    Some(TrainingPlan {
        char_id, cards, gold, level, exp, previous_level, previous_exp, used: exp_total - remaining,
    })
}

pub fn upgrade_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    exp_mats: &[(String, i64)],
) -> RuleResult<GrowthOutcome> {
    let package = package.or_internal("内容包缺失，无法读取升级曲线")?;
    let Some(plan) = training_plan(state, package, char_inst_id, exp_mats) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    let TrainingPlan { char_id, cards, gold, level, exp, previous_level, previous_exp, used } = plan;
    let costs = cards.iter().map(|(id, count)| (id.as_str(), false, *count));
    dtnext_rules_core::item::pay_materials(state, Some((package, now)), costs.chain([("龙门币", true, gold)]))?;
    let level_changed = level != previous_level;
    let exp_changed = exp != previous_exp;
    if level_changed {
        set_char_value(state, char_inst_id, "level", json!(level))?;
    }
    if exp_changed || level_changed {
        set_char_value(state, char_inst_id, "exp", json!(exp))?;
    }
    reconcile_skills(state, package, char_inst_id, &char_id)?;
    record_char_growth(state, package, now, char_inst_id, CharGrowth::Training {
        exp: used,
        gold,
        previous_level: level_changed.then_some(previous_level),
    })?;
    Ok(GrowthOutcome::done(char_inst_id))
}

struct Evolution {
    char_id: String,
    previous: i64,
    phase: i64,
    gold: Option<i64>,
}

impl Evolution {
    fn apply(self, state: &mut PlayerState, package: &Package, now: i64, inst: i64) -> RuleResult<GrowthOutcome> {
        let Self { char_id, previous, phase, gold } = self;
        set_char_value(state, inst, "evolvePhase", json!(phase))?;
        set_char_value(state, inst, "level", json!(1))?;
        set_char_value(state, inst, "exp", json!(0))?;
        if phase >= 2 {
            set_char_value(state, inst, "skin", json!(format!("{char_id}#2")))?;
        }
        reconcile_skills(state, package, inst, &char_id)?;
        reconcile_equips(state, inst, &char_id, &char_equips(package, &char_id))?;
        record_char_growth(state, package, now, inst, CharGrowth::Evolve { previous, phase, gold })?;
        Ok(GrowthOutcome::done(inst))
    }
}

fn evolution_plan(
    state: &mut PlayerState, package: &Package, inst: i64, phase: i64,
) -> Option<(Evolution, Vec<CharCostItem>)> {
    let (char, char_id) = trainable_char(state, package, inst)?;
    let previous = char.field_i64("evolvePhase").unwrap_or(0).max(0);
    // 只扣目标阶段材料，跨阶段会漏扣中间阶段的费用。
    if previous.checked_add(1)? != phase {
        return None;
    }
    let phases = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id)?.list("Phases")?;
    if phase as usize >= phases.len() {
        return None;
    }
    let cap = phases.table(previous as usize)?.i64("MaxLevel").filter(|level| *level > 0)?;
    if char.field_i64("level").unwrap_or(1) < cap {
        return None;
    }
    let mut costs = Vec::new();
    if let Some(list) = phases.table(phase as usize).and_then(|row| row.list("EvolveCost")) {
        merge_costs(&mut costs, cost_items(package, list).filter(|item| !item.id.is_empty()));
    }
    let gold = evolve_gold(package, &char_id, phase)?;
    if gold > 0 {
        costs.push(CharCostItem { id: GOLD_ITEM.into(), ty: GOLD_TYPE.into(), count: gold });
    }
    costs_affordable(state, &costs).then_some((Evolution { char_id, previous, phase, gold: Some(gold) }, costs))
}

pub fn evolve_char(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    dest_evolve_phase: i64,
) -> RuleResult<GrowthOutcome> {
    let package = package.or_internal("内容包缺失，无法读取精英化配置")?;
    let Some((plan, costs)) = evolution_plan(state, package, char_inst_id, dest_evolve_phase) else {
        return Ok(GrowthOutcome::empty(char_inst_id));
    };
    pay_costs(state, package, now, &costs)?;
    plan.apply(state, package, now, char_inst_id)
}

#[derive(Clone, Copy)]
enum Voucher {
    Elite,
    MaxLevel,
    Specialize(i64),
}

enum VoucherEffect {
    Evolve(Evolution),
    Level { previous: i64, level: i64 },
    Skill { char: Map<String, Value>, template: Option<String>, skills: Vec<Value> },
}

fn voucher_effect(
    state: &mut PlayerState, package: &Package, now: i64, char_inst_id: i64,
    item_id: &str, item_inst_id: &str, voucher: Voucher,
) -> Option<(String, VoucherEffect)> {
    let (char, char_id) = trainable_char(state, package, char_inst_id)?;
    let rarity = rarity_index(package, &char_id)?;
    let family = match voucher {
        Voucher::Elite => VOUCHER_ELITE_II,
        Voucher::MaxLevel => VOUCHER_LEVELMAX,
        Voucher::Specialize(_) => VOUCHER_SPECIALLEVELMAX,
    };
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
    let phase = char.field_i64("evolvePhase").unwrap_or(0);
    let effect = match voucher {
        Voucher::Elite if phase < 2 => VoucherEffect::Evolve(Evolution {
            char_id, previous: phase, phase: 2, gold: None,
        }),
        Voucher::MaxLevel => {
            let level = phase_max_level(package, &char_id, phase.max(0))?;
            let previous = char.field_i64("level").unwrap_or(1);
            // 满级时客户端隐藏入口，重复请求也不能扣券。
            if previous >= level {
                return None;
            }
            VoucherEffect::Level { previous, level }
        }
        Voucher::Specialize(skill_index) => {
            let (_, template, profile) = dtnext_rules_core::character::active_profile_ref(&char)?;
            let template = template.map(str::to_owned);
            let mut skills = profile.field_array("skills")?.clone();
            let skill = skills.get_mut(usize::try_from(skill_index).ok()?)?.as_object_mut()?;
            if skill.field_i64("unlock") != Some(1) || skill.field_i64("state").unwrap_or(0) != 0
                || skill.field_i64("completeUpgradeTime").unwrap_or(-1) > 0
                || skill.field_i64("specializeLevel").unwrap_or(0) >= 3
            {
                return None;
            }
            skill.insert("specializeLevel".into(), json!(3));
            skill.insert("state".into(), json!(0));
            skill.insert("completeUpgradeTime".into(), json!(-1));
            VoucherEffect::Skill { char, template, skills }
        }
        Voucher::Elite => return None,
    };
    Some((inst_id, effect))
}

fn use_voucher(
    state: &mut PlayerState, package: Option<&Package>, now: i64, inst: i64,
    item_id: &str, item_inst_id: &str, voucher: Voucher,
) -> RuleResult<GrowthOutcome> {
    let package = package.or_internal("内容包缺失，无法校验证书")?;
    let Some((key, effect)) = voucher_effect(state, package, now, inst, item_id, item_inst_id, voucher) else {
        return Ok(GrowthOutcome::empty(inst));
    };
    dtnext_rules_core::item::Resource::Consumable(item_id, &key).debit(state, None, item_id, 1)?;
    match effect {
        VoucherEffect::Evolve(plan) => return plan.apply(state, package, now, inst),
        VoucherEffect::Level { previous, level } => {
            set_char_value(state, inst, "level", json!(level))?;
            set_char_value(state, inst, "exp", json!(0))?;
            record_char_growth(state, package, now, inst, CharGrowth::MaxLevelVoucher { previous })?;
        }
        VoucherEffect::Skill { char, template, skills } => {
            dtnext_rules_core::character::set_profile_value(
                state, inst, &char, template.as_deref(), "skills", Value::Array(skills),
            )?;
            dtnext_rules_core::mission::on_upgrade_specialization(state, package, 3)?;
        }
    }
    Ok(GrowthOutcome::done(inst))
}

pub fn evolve_char_use_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    item_id: &str,
    item_inst_id: &str,
    now: i64,
) -> RuleResult<GrowthOutcome> {
    use_voucher(state, package, now, char_inst_id, item_id, item_inst_id, Voucher::Elite)
}

pub fn upgrade_char_level_max_use_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    item_id: &str,
    item_inst_id: &str,
    now: i64,
) -> RuleResult<GrowthOutcome> {
    use_voucher(state, package, now, char_inst_id, item_id, item_inst_id, Voucher::MaxLevel)
}

pub fn upgrade_specialized_skill_use_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    skill_index: i64,
    item_id: &str,
    item_inst_id: &str,
    now: i64,
) -> RuleResult<GrowthOutcome> {
    use_voucher(state, package, now, char_inst_id, item_id, item_inst_id, Voucher::Specialize(skill_index))
}
