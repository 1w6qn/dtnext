mod catalog;
mod cost;
mod probability;

pub use catalog::{
    CharNameIndex, ExtraOutcomeItem, formula_unlocked, FormulaCost, ItemCatalog, ItemInfo,
    WorkshopCatalog, WorkshopFormula,
};
pub(crate) use catalog::load_char_names;
use cost::{AP_PER_POINT, effective_ap_cost_with_fix};
pub use cost::{effective_ap_cost, effective_ap_cost_with, effective_gold_cost};
pub(crate) use cost::{CostRule, CostRuleKind, parse_cost_rule};
use probability::{
    CHARGE_SKILLS, extra_outcome_multiplier_with_fix, first_tag_number_after, formula_type,
    targets_match,
};
pub use probability::{
    extra_outcome_multiplier, forced_drop_from_buffs, forced_drop_item, ForcedDrop,
    workshop_prob_context, WorkshopProbContext, ws_bonus_threshold,
};
pub(crate) use probability::{charge_skill, probability_factor};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::tables::{BUILDING_TABLE, ITEMS_CONTAINER, ITEM_TABLE};
use crate::random::RandomSource;
pub use crate::random::batch_seed as synthesis_seed;
use dtnext_rules_core::prelude::*;
use crate::construction::ITEM_TYPE_GOLD;
use crate::skills::{buff_group_key, ActiveBuff};
use crate::mood::{
    BUILDING_AP_FIX, parse_percent_values, read_building_ap, MAX_AP, MOOD_AP_PER_POINT,
};
use crate::workshop::to_buff_type;

const WORKSHOP_FORMULAS_FIELD: &str = "WorkshopFormulas";
const FORMULA_TYPE_ENUM: &str = "enum__Torappu_BuildingData_FormulaItemType";
pub(crate) const WORKSHOP_ROOM: &str = "WORKSHOP";
const FIXED_WORKSHOP_AP_COST: &[&str] = &["building", "fixedWorkshopApCostSince"];
const WORKSHOP_DORM_THRESHOLD_FIX: &[&str] = &["building", "workshopDormThresholdFixAt"];
const FIXED_WORKSHOP_CHARGE: &[&str] = &["building", "fixedWorkshopChargeSince"];

const WORKSHOP_BONUS_DECODED: &[&str] = &["building", "workshopBonusDecodedSince"];

pub fn workshop_bonus_decode_enabled(state: &mut PlayerState) -> bool {
    crate::skills::SKILL_DATA_FIXES.enabled(state)
        || crate::ext::ext_get_i64(state, WORKSHOP_BONUS_DECODED).is_some()
}

pub fn enable_workshop_bonus_decode(state: &mut PlayerState, now: i64) -> RuleResult {
    crate::ext::ext_set_i64(state, WORKSHOP_BONUS_DECODED, now)?;
    Ok(())
}

activation_switch!(FIXED_WORKSHOP_AP_COST, fixed_workshop_ap_cost_enabled, enable_fixed_workshop_ap_cost);

activation_switch!(FIXED_WORKSHOP_CHARGE, fixed_workshop_charge_enabled, enable_fixed_workshop_charge);

activation_switch!(
    WORKSHOP_DORM_THRESHOLD_FIX,
    workshop_dorm_threshold_fix_enabled,
    enable_workshop_dorm_threshold_fix,
);

/// 2.8.01 的 Targets 只标 F_EVOLVE，技能描述还按主产物区分材料系列和单品。
pub(crate) fn scoped_outputs(buff_id: &str) -> Option<&'static [&'static str]> {
    Some(match buff_id {
        "workshop_formula_device[000]" => &["30062", "30063", "30064"],
        "workshop_formula_device[020]" => &["30042", "30043", "30044"],
        "workshop_formula_device[021]" | "workshop_formula_cost5[100]" => &["30043"],
        "workshop_formula_device[030]" => &["30032", "30033", "30034"],
        "workshop_formula_device[050]" => &["30012", "30013", "30014"],
        "workshop_formula_device[060]" => &["30052", "30053", "30054"],
        "workshop_formula_device[070]" | "workshop_formula_cost5[000]" => &["31033", "31034", "30145"],
        "workshop_formula_device[080]" => &["31094", "30165"],
        "workshop_formula_device[111]" => &["31024"],
        _ => return None,
    })
}

pub(crate) fn skill_matches_item(buff: &ActiveBuff, formula: &WorkshopFormula) -> bool {
    scoped_outputs(&buff.buff_id).is_none_or(|ids| ids.contains(&formula.item_id.as_str()))
}

pub use crate::formula_unlock::{RoomRequirement as UnlockRoom, StageRequirement as UnlockStage};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SynthesisOutcome {
    /// 实际合成次数（0 = no-op，调用方回空 delta + `results: null`）。
    pub applied: i64,
    pub item_id: Option<String>,
    /// 实际入库的主产物数量，不是合成次数。
    pub gained: i64,
    /// 实际入库的副产物，按计划首中顺序合并同 ID。
    pub bonus: Vec<(String, i64)>,
    pub ap_restore: i64,
    pub ap_cost_per: i64,
    pub gold_cost_per: i64,
}

fn workshop_recovery_pace(buffs: &[ActiveBuff], formula_type: &str) -> Option<i64> {
    for buff in buffs {
        if !buff.description.contains("没有产出副产品")
            || !buff.description.contains("恢复自身一次心情")
        {
            continue;
        }
        if !targets_match(buff, formula_type) {
            continue;
        }
        let pace = first_tag_number_after(&buff.description, "每").unwrap_or(0.0) as i64;
        if pace > 0 {
            return Some(pace);
        }
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SynthesisPlan {
    pub formula_id: String,
    pub item_id: String,
    pub formula_type: String,
    pub item_count: i64,
    pub applied: i64,
    pub ap_cost_per: i64,
    pub gold_cost_per: i64,
    pub costs: Vec<(i64, String, i64)>,
    pub bonus: Vec<(String, i64)>,
    pub ap_restore: i64,
    pub workshop_char: Option<i64>,
    pub workshop_slot: Option<String>,
    pub bonus_active: i64,
    pub bonus_state: Vec<(String, i64, i64)>,
    pub update_bonus: bool,
    pub no_addition: Option<i64>,
}

pub(crate) fn buff_context(
    state: &mut PlayerState,
    package: &Package,
    buffs: &[ActiveBuff],
) -> RuleResult<WorkshopProbContext> {
    if buffs.iter().any(|buff| buff.description.contains("<$cc.bd_")) {
        let catalog = WorkshopCatalog::load(package);
        return workshop_prob_context(state, &catalog.names, Some(package));
    }
    if buffs.iter().any(|buff| buff.description.contains("宿舍")) {
        let catalog = WorkshopCatalog::load(package);
        return Ok(probability::dorm_context(state, &catalog.names));
    }
    Ok(WorkshopProbContext::default())
}

pub fn plan_workshop_synthesis(
    state: &mut PlayerState,
    package: &Package,
    formula_id: &str,
    times: i64,
    rng: &mut impl RandomSource,
) -> RuleResult<Option<SynthesisPlan>> {
    if times <= 0 {
        return Ok(None);
    }
    let catalog = WorkshopCatalog::load(package);
    let formula = some_or!(catalog.formulas.get(formula_id), return Ok(None));
    if !formula_unlocked(state, formula) {
        return Ok(None);
    }
    let mut workshop_slot = None;
    let workshop_char = crate::room::slot_ids(state, WORKSHOP_ROOM).into_iter().find_map(|slot| {
        let operator = crate::workshop::workshop_operator(state, &slot)?;
        workshop_slot = Some(slot);
        Some(operator)
    });
    let working = workshop_char.as_ref().filter(|(_, _, ap)| *ap > 0.0);
    let can_bonus = working.is_some();
    let buffs = working.map_or_else(Vec::new, |(_, operator, _)| {
        operator.buffs(package, WORKSHOP_ROOM, false)
    });
    let prob_ctx = buff_context(state, package, &buffs)?;
    let fixed_ap_cost = fixed_workshop_ap_cost_enabled(state);
    let (ap_cost_per, gold_cost_per) = if can_bonus {
        (
            effective_ap_cost_with_fix(&buffs, formula, &prob_ctx, fixed_ap_cost),
            effective_gold_cost(&buffs, formula),
        )
    } else {
        (formula.ap_cost.max(0), formula.gold_cost.max(0))
    };
    // 手续费和配方中的龙门币共用余额，重复材料也按合计消耗计算。
    let inputs = formula.costs.iter().map(|cost| {
        (crate::item::Resource::material(&cost.id, cost.ty == ITEM_TYPE_GOLD), cost.count)
    });
    let fee = crate::item::Resource::Wallet(dtnext_state::WalletCurrency::Gold);
    let per_batch = crate::item::Resource::totals(inputs.chain([(fee, gold_cost_per)]))
        .or_bad_request("加工成本溢出")?;
    let mut affordable = crate::formula::affordable_batches(state, times, per_batch);
    if let Some((_, _, ap)) = &workshop_char {
        if ap_cost_per > 0 {
            // 单次消耗是整数 raw AP；仅计算可合成次数时舍去不足 1 raw AP 的部分。
            affordable = affordable.min(ap.max(0.0) as i64 / ap_cost_per);
        }
    }
    if affordable <= 0 {
        return Ok(None);
    }
    let ftype = formula_type(formula);
    let charge_skill_active = buffs.iter().any(|buff| {
        CHARGE_SKILLS.iter().any(|skill| skill.group == buff_group_key(&buff.buff_id))
    });
    let bonus_ids: Vec<_> = working
        .and_then(|(_, operator, _)| catalog.bonus.get(&operator.id))
        .into_iter()
        .flatten()
        .filter(|id| !formula.extra_outcome_group.is_empty() && charge_skill(id).is_some_and(|skill| {
            skill.ap.contains(&formula.ap_cost) && buffs.iter().any(|buff| {
                buff_group_key(&buff.buff_id) == skill.group && targets_match(buff, &ftype)
            })
        }))
        .cloned()
        .collect();
    let bonus_active = if charge_skill_active {
        1
    } else {
        state.get_i64_or_zero(&["building", "status", "workshop", "bonusActive"])
    };
    let mut bonus_entries: HashMap<String, (i64, i64)> = HashMap::new();
    if let Some(keys) = state.object_keys(&["building", "status", "workshop", "bonus"]) {
        for key in keys {
            let value = some_or!(state.get(&["building", "status", "workshop", "bonus", &key]), continue);
            let items = some_or!(value.as_array(), continue);
            let cur = items.first().and_then(|v| v.as_i64()).unwrap_or(0);
            let total = items.get(1).and_then(|v| v.as_i64()).unwrap_or(1);
            bonus_entries.insert(key, (cur, total));
        }
    }
    let multiplier = if can_bonus {
        extra_outcome_multiplier_with_fix(&buffs, formula, &prob_ctx, fixed_ap_cost)
    } else {
        1.0
    };
    let outcome_rate = (formula.extra_outcome_rate * multiplier).clamp(0.0, 1.0);
    let recovery_pace = if can_bonus {
        workshop_recovery_pace(&buffs, &ftype)
    } else {
        None
    };
    // 「产出 T{档} 品质的副产品时必定为 X」：只影响命中后的产物替换，不消耗随机数。
    let forced_drop = if can_bonus {
        forced_drop_from_buffs(&buffs, &ftype)
    } else {
        None
    };
    let mut bonus: Vec<(String, i64)> = Vec::new();
    let mut no_bonus_crafts = 0i64;
    let mut touched: Vec<String> = Vec::new();
    for _ in 0..affordable {
        let natural = can_bonus
            && !formula.extra_outcome_group.is_empty()
            && outcome_rate > 0.0
            && rng.next_f64() < outcome_rate;
        let mut guaranteed = false;
        for bonus_id in &bonus_ids {
            if !touched.iter().any(|id| id == bonus_id) {
                touched.push(bonus_id.clone());
            }
            let total = ws_bonus_threshold(bonus_id);
            let entry = bonus_entries.entry(bonus_id.clone()).or_insert((0, total));
            if !natural {
                let next = entry.0.clamp(0, total).saturating_add(ap_cost_per / AP_PER_POINT);
                guaranteed |= next >= total;
                *entry = (next % total, total);
            }
        }
        let mut gained = false;
        if guaranteed || natural {
            if let Some(item) = crate::random::weighted_product(
                &formula.extra_outcome_group, |item| item.weight, rng.next_f64(),
            ) {
                let item_id = forced_drop_item(&item.item_id, forced_drop.as_ref(), &catalog.items);
                crate::item::merge_count(&mut bonus, &item_id, item.item_count);
                gained = true;
            }
        }
        if !gained {
            no_bonus_crafts += 1;
        }
    }
    let bonus_state: Vec<(String, i64, i64)> = touched
        .iter()
        .filter_map(|id| {
            bonus_entries
                .get(id)
                .map(|(cur, total)| (id.clone(), *cur, *total))
        })
        .collect();
    let mut no_addition = None;
    let mut ap_restore = 0i64;
    if let (Some(pace), Some(slot_id)) = (recovery_pace, workshop_slot.as_deref()) {
        let before = state
            .get_i64_or_zero(&[
                "building",
                "rooms",
                WORKSHOP_ROOM,
                slot_id,
                "statistic",
                "noAddition",
            ]);
        let total = before + no_bonus_crafts;
        let triggers = total / pace;
        let after = total % pace;
        no_addition = Some(after);
        ap_restore = triggers * ap_cost_per;
    }
    let costs = formula
        .costs
        .iter()
        .map(|cost| (cost.ty, cost.id.clone(), cost.count.max(0) * affordable))
        .collect();
    Ok(Some(SynthesisPlan {
        formula_id: formula.formula_id.clone(),
        item_id: formula.item_id.clone(),
        formula_type: formula.formula_type.clone(),
        item_count: formula.count.max(0),
        applied: affordable,
        ap_cost_per,
        gold_cost_per,
        costs,
        bonus,
        ap_restore,
        workshop_char: workshop_char.as_ref().map(|(inst, ..)| *inst),
        workshop_slot,
        bonus_active,
        bonus_state,
        update_bonus: charge_skill_active || !bonus_ids.is_empty(),
        no_addition,
    }))
}

pub fn apply_workshop_synthesis(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    plan: &SynthesisPlan,
) -> RuleResult<SynthesisOutcome> {
    let fee = plan.gold_cost_per.checked_mul(plan.applied).or_bad_request("加工手续费溢出")?;
    let costs = plan.costs.iter().map(|(ty, id, total)| (id.as_str(), *ty == ITEM_TYPE_GOLD, *total));
    crate::item::pay_materials(state, Some((package, now)), costs.chain([("龙门币", true, fee)]))?;
    if let Some(inst) = plan.workshop_char {
        let cost = plan.ap_cost_per * plan.applied;
        let key = inst.to_string();
        let path = ["building", "chars", &key, "ap"];
        if BUILDING_AP_FIX.enabled(state) {
            if cost > 0 {
                let ap = state.get_f64(&path).unwrap_or(0.0);
                state.set_f64(&path, (ap - cost as f64).max(0.0))?;
            }
            if plan.ap_restore > 0 {
                let ap = state.get_f64(&path).unwrap_or(0.0);
                state.set_f64(&path, (ap + plan.ap_restore as f64).min(MAX_AP as f64))?;
            }
        } else {
            if cost > 0 {
                let ap = state.get_i64_or_zero(&path);
                state.set_i64(&path, (ap - cost).max(0))?;
            }
            if plan.ap_restore > 0 {
                let ap = state.get_i64_or_zero(&path);
                state.set_i64(&path, (ap + plan.ap_restore).min(MAX_AP))?;
            }
        }
    }
    let gained = plan.item_count.checked_mul(plan.applied).or_bad_request("加工产出溢出")?;
    let products = std::iter::once((&plan.item_id, gained))
        .chain(plan.bonus.iter().map(|(id, count)| (id, *count)));
    for (id, count) in products {
        if count > 0 {
            crate::item::Resource::Inventory(id).credit(state, count)?;
        }
    }
    if plan.update_bonus {
        for (bonus_id, cur, total) in &plan.bonus_state {
            state.set_value(
                &["building", "status", "workshop", "bonus", bonus_id],
                serde_json::json!([cur, total]),
            )?;
        }
        state.set_i64(
            &["building", "status", "workshop", "bonusActive"],
            plan.bonus_active,
        )?;
    }
    if let (Some(after), Some(slot_id)) = (plan.no_addition, plan.workshop_slot.as_deref()) {
        state.set_i64(
            &[
                "building",
                "rooms",
                WORKSHOP_ROOM,
                slot_id,
                "statistic",
                "noAddition",
            ],
            after,
        )?;
    }
    // 勋章按同族不同配方数计，批量和拆单均不重复。
    if plan.applied > 0 {
        crate::medal::record_workshop_group(state, &plan.formula_type, &plan.formula_id)?;
    }
    Ok(SynthesisOutcome {
        applied: plan.applied,
        item_id: Some(plan.item_id.clone()),
        gained,
        bonus: plan.bonus.clone(),
        ap_restore: plan.ap_restore,
        ap_cost_per: plan.ap_cost_per,
        gold_cost_per: plan.gold_cost_per,
    })
}
