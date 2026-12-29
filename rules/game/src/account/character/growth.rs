// 客户端要求业务拒绝也返回 2xx 和空增量。
use dtnext_rules_core::prelude::*;
pub use dtnext_rules_core::character::GAME_DATA_TABLE;
use dtnext_rules_core::character::{
    char_rarity, char_row, official_skills, cost_items, costs_affordable, pay_costs, ProfileRow,
    SkillEdit, set_char_value, level_cap, phase_max_level, SKIN_TABLE,
};
use dtnext_rules_core::item::{consumable, item_type_name};
use dtnext_state::ObjectRow;
use dtnext_rules_core::special_operator::is_special_operator;
use crate::progression::account::{record_char_growth, CharGrowth};
use crate::char_ops::merge_costs;
use crate::equip::catalog::{char_equips, reconcile_profile, EquipInfo};

pub use dtnext_rules_core::tables::{ITEM_TABLE, ITEMS_CONTAINER};
pub use dtnext_data::tables::EXP_ITEMS_CONTAINER;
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
        crate::accrue::refresh_staffing(&mut prepared, Some(package), now)?;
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
    let root = package.root(GAME_DATA_TABLE)?;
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

fn evolve_gold(package: &Package, char_id: &str, dest_phase: i64) -> Option<i64> {
    if dest_phase < 1 {
        return None;
    }
    let rarity = char_rarity(package, char_id)?;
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
        .exp_item(item_id)?
        .i64("GainExp")
        .filter(|value| *value > 0)
}

fn voucher_matches(package: &Package, item_id: &str, family: &str, rarity: i64) -> bool {
    let ty = some_or!(item_type_name(package, item_id), return false);
    let rest = some_or!(ty.strip_prefix(family), return false);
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
    let Some(operator) = char_row(state, char_inst_id) else { return Ok(false) };
    let evolve = operator.get_i64("evolvePhase").unwrap_or(0);
    let Some(base) = ProfileRow::base(operator) else { return Ok(false) };
    let current_default = base.data.get_i64("defaultSkillIndex");
    let existing = base.data.get_value("skills").unwrap_or_default();
    let official = official_skills(package, char_id);
    let mut kept: Vec<_> = existing.array_items().filter(|entry| entry.is_object()).filter(|entry| {
        let id = entry.field_str("skillId").unwrap_or_default();
        official.iter().any(|(skill_id, _)| skill_id == id)
            || entry.field_i64("specializeLevel").unwrap_or(0) > 0
            || entry.field_i64("state") == Some(1)
    }).collect();
    let mut ordered = Vec::with_capacity(official.len());
    for (id, phase) in official {
        let unlocked = i64::from(phase <= evolve);
        let entry = match kept.iter().position(|item| item.field_str("skillId") == Some(&id)) {
            Some(index) => {
                let mut entry = kept.remove(index).clone();
                entry["unlock"] = unlocked.into();
                entry
            }
            None => json!({
                "skillId": id, "unlock": unlocked, "state": 0,
                "specializeLevel": 0, "completeUpgradeTime": -1,
            }),
        };
        ordered.push(entry);
    }
    ordered.extend(kept.into_iter().cloned());
    let unlocked = dtnext_rules_core::character::skill_unlocked;
    let next_default = if ordered.is_empty() {
        current_default.filter(|&index| index != -1).map(|_| -1)
    } else if current_default.and_then(|i| ordered.get(i as usize)).is_some_and(unlocked) {
        None
    } else {
        Some(ordered.iter().position(unlocked).unwrap_or(0) as i64)
    };
    let mut changed = false;
    let slot = base.slot.to_owned_slot();
    if existing.as_array() != Some(&ordered) {
        changed = slot.set_skills(state, char_inst_id, ordered)?;
    }
    if let Some(index) = next_default {
        changed |= slot.set_default_skill(state, char_inst_id, index)?;
    }
    Ok(changed)
}

pub(crate) fn reconcile_equips(
    state: &mut PlayerState,
    char_inst_id: i64,
    char_id: &str,
    infos: &[EquipInfo<'_>],
) -> RuleResult<bool> {
    let Some(operator) = char_row(state, char_inst_id) else { return Ok(false) };
    let Some(base) = ProfileRow::base(operator) else { return Ok(false) };
    let previous = base.data.get_str("currentEquip");
    let existing = base.data.get_value("equip");
    let (equips, selected) = reconcile_profile(
        infos, char_id, operator.get_i64_or_zero("evolvePhase"),
        existing.as_ref().and_then(Value::as_object), previous.as_deref(),
    );
    let selection_changed = selected.as_deref() != previous.as_deref();
    let slot = base.slot.to_owned_slot();
    let mut changed = slot.set_equips(state, char_inst_id, equips)?;
    if selection_changed {
        changed |= slot.select_equip(state, char_inst_id, selected.as_deref())?;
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
        let initial = some_or!(self.initial_paid, return 0);
        // 与 PC 2.8.01 的 CharacterLvlupViewModel._CalcTargetLevel 保持相同的运算顺序和舍入误差。
        let quoted = (self.final_partial - initial) + self.complete as f64;
        (quoted + f64::from(0.000_01_f32) + 0.5).max(0.0) as i64
    }
}

pub(crate) struct TrainableChar<'a> {
    pub id: String,
    pub row: ObjectRow<'a>,
}

pub(crate) fn trainable_char<'a>(
    state: &'a mut PlayerState, package: &Package, inst: i64,
) -> Option<TrainableChar<'a>> {
    let row = char_row(state, inst)?;
    let id = row.get_str("charId")?;
    (!is_special_operator(package, &id)).then(|| TrainableChar { id: id.into_owned(), row })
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
    let TrainableChar { id: char_id, row } = trainable_char(state, package, inst)?;
    let phase = row.get_i64("evolvePhase").unwrap_or(0).max(0);
    let max_level = level_cap(package, &char_id, phase)?;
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
    let previous_level = row.get_i64("level").unwrap_or(0);
    let previous_exp = row.get_i64("exp").unwrap_or(0);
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
        if let Some(skin) = package.list(SKIN_TABLE, "BuildinEvolveMap", &char_id)
            .and_then(|entries| entries.find_by_i64("Key", phase)?.nonempty_str("Value"))
        {
            let base = char_row(state, inst).and_then(ProfileRow::base)
                .or_internal("精英化干员缺少基础职业")?;
            let slot = base.slot.to_owned_slot();
            slot.set_skin(state, inst, skin)?;
        }
        reconcile_skills(state, package, inst, &char_id)?;
        reconcile_equips(state, inst, &char_id, &char_equips(package, &char_id))?;
        record_char_growth(state, package, now, inst, CharGrowth::Evolve { previous, phase, gold })?;
        Ok(GrowthOutcome::done(inst))
    }
}

fn evolution_plan(
    state: &mut PlayerState, package: &Package, inst: i64, phase: i64,
) -> Option<(Evolution, Vec<RewardBundle>)> {
    let TrainableChar { id: char_id, row } = trainable_char(state, package, inst)?;
    let previous = row.get_i64("evolvePhase").unwrap_or(0).max(0);
    // 只扣目标阶段材料，跨阶段会漏扣中间阶段的费用。
    if previous.checked_add(1)? != phase {
        return None;
    }
    let phases = package.character(&char_id)?.list("Phases")?;
    let cap = phase_max_level(phases, previous)?;
    if row.get_i64("level").unwrap_or(1) < cap {
        return None;
    }
    let mut costs = Vec::new();
    let items = phases.table(phase as usize)?.table_list_or_empty("EvolveCost")?;
    merge_costs(&mut costs, cost_items(package, items).ok()?);
    let gold = evolve_gold(package, &char_id, phase)?;
    if gold > 0 {
        costs.push(RewardBundle::new(GOLD_ITEM, gold, GOLD_TYPE));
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
    Skill(SkillEdit),
}

fn voucher_effect(
    state: &mut PlayerState, package: &Package, char_inst_id: i64, item_id: &str, voucher: Voucher,
) -> Option<VoucherEffect> {
    let TrainableChar { id: char_id, row } = trainable_char(state, package, char_inst_id)?;
    let rarity = char_rarity(package, &char_id)?;
    let family = match voucher {
        Voucher::Elite => VOUCHER_ELITE_II,
        Voucher::MaxLevel => VOUCHER_LEVELMAX,
        Voucher::Specialize(_) => VOUCHER_SPECIALLEVELMAX,
    };
    if !voucher_matches(package, item_id, family, rarity) {
        return None;
    }
    let phase = row.get_i64("evolvePhase").unwrap_or(0);
    let effect = match voucher {
        Voucher::Elite if phase < 2 => VoucherEffect::Evolve(Evolution {
            char_id, previous: phase, phase: 2, gold: None,
        }),
        Voucher::MaxLevel if phase == 2 => {
            let level = level_cap(package, &char_id, phase)?;
            let previous = row.get_i64("level").unwrap_or(1);
            // 满级时客户端隐藏入口，重复请求也不能扣券。
            if previous >= level {
                return None;
            }
            VoucherEffect::Level { previous, level }
        }
        Voucher::Specialize(skill_index) if phase == 2 => {
            if !crate::specialization::has_max_main_skill(package, &char_id, row.get_i64("mainSkillLvl")?) {
                return None;
            }
            let mut edit = ProfileRow::active(row)?.edit_skill(skill_index)?;
            let skill = edit.skill();
            if !dtnext_rules_core::character::skill_unlocked(skill) || skill.field_i64("state").unwrap_or(0) != 0
                || skill.field_i64("completeUpgradeTime").unwrap_or(-1) > 0
                || skill.field_i64("specializeLevel").unwrap_or(0) >= 3
            {
                return None;
            }
            let pending = state.object_rows(&["building", "rooms", "TRAINING"]).into_iter().flatten()
                .filter_map(|(_, room)| room.member("trainee"))
                .any(|trainee| trainee.get_i64("charInstId") == Some(char_inst_id)
                    && trainee.get_i64("targetSkill") == Some(skill_index)
                    && matches!(trainee.get_i64("state"), Some(1 | 2)));
            if pending {
                return None;
            }
            edit.complete(3);
            VoucherEffect::Skill(edit)
        }
        _ => return None,
    };
    Some(effect)
}

fn use_voucher(
    state: &mut PlayerState, package: Option<&Package>, now: i64, inst: i64,
    item_id: &str, item_inst_id: &str, voucher: Voucher,
) -> RuleResult<GrowthOutcome> {
    let package = package.or_internal("内容包缺失，无法校验证书")?;
    let Some(payment) = consumable::selected_payment(state, now, item_id, Some(item_inst_id), 1)? else {
        return Ok(GrowthOutcome::empty(inst));
    };
    let Some(effect) = voucher_effect(state, package, inst, item_id, voucher) else {
        return Ok(GrowthOutcome::empty(inst));
    };
    payment.apply(state)?;
    match effect {
        VoucherEffect::Evolve(plan) => return plan.apply(state, package, now, inst),
        VoucherEffect::Level { previous, level } => {
            set_char_value(state, inst, "level", json!(level))?;
            set_char_value(state, inst, "exp", json!(0))?;
            record_char_growth(state, package, now, inst, CharGrowth::MaxLevelVoucher { previous })?;
        }
        VoucherEffect::Skill(edit) => {
            edit.save(state, inst)?;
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
