//! 客户端以 raw AP 比较成本门槛，投影时每点换算为 360000。
//! 官服存档的 rate 为倍率，activeBonus 只提供配置。PC 未使用 fFix，保留其中性形状。

pub mod synthesis;

use crate::timeline::ActivationFlag;
use dtnext_rules_core::prelude::*;
use crate::skills::{buff_group_key, Operator};
use synthesis::{
    buff_context, charge_skill, effective_ap_cost, extra_outcome_multiplier,
    fixed_workshop_ap_cost_enabled, fixed_workshop_charge_enabled, parse_cost_rule,
    probability_factor, scoped_outputs, skill_matches_item, ws_bonus_threshold, CostRule,
    CostRuleKind, WorkshopCatalog, WorkshopProbContext, WORKSHOP_ROOM,
};
use crate::ActiveBuff;

pub const FORMULA_WIRE: ActivationFlag = ActivationFlag(&["building", "workshopFormulaWireSince"]);

pub fn neutral_workshop_buff() -> Value {
    json!({
        "rate": {"all": 1, "W_EVOLVE": 1, "W_BUILDING": 1, "W_ASC": 1, "W_SKILL": 1},
        "cost": {"type": "", "limit": 0, "reduction": 0},
        "costRe": {"type": "", "from": 0, "change": 0},
        "frate": [],
        "recovery": {"type": "", "pace": 0, "recover": 0},
        "goldFree": {"W_EVOLVE": 0},
        "costForce": {"type": "", "cost": 0},
        "fFix": {"asRarity": {}},
        "activeBonus": {},
        "apRate": {"all": {"2880000": 1}},
        "costDevide": {"type": "", "limit": 0, "denominator": 1},
        "costFormula": null,
    })
}

pub(crate) fn to_buff_type(target: &str) -> String {
    if target.starts_with("W_") {
        target.to_string()
    } else {
        format!("W_{}", target.trim_start_matches("F_"))
    }
}

fn buff_types(buff: &ActiveBuff) -> Vec<String> {
    buff.targets.iter().map(|t| to_buff_type(t)).collect()
}

fn first_tag_number(text: &str, tag: &str) -> Option<f64> {
    let start = text.find(tag)? + tag.len();
    let rest = &text[start..];
    let end = rest.find('<')?;
    parse_number(&rest[..end])
}

fn tag_number_before(text: &str, anchor: &str, tag: &str) -> Option<f64> {
    let idx = text.find(anchor)?;
    let head = &text[..idx];
    let start = head.rfind(tag)? + tag.len();
    let rest = &head[start..];
    let end = rest.find('<')?;
    parse_number(&rest[..end])
}

/// JSON 数值：整数值写成整数（与官方存档一致，如 `cost: 2` 而非 `2.0`）。
fn json_number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn ap_raw(points: f64) -> f64 {
    points * crate::mood::MOOD_AP_PER_POINT as f64
}

fn parse_number(raw: &str) -> Option<f64> {
    let cleaned = raw.trim().trim_end_matches('%').trim();
    cleaned.parse::<f64>().ok()
}

fn project_buff(out: &mut Value, buff: &ActiveBuff, fixed_ap_cost: bool, ctx: &WorkshopProbContext) {
    let description = buff.description.as_str();
    let types = buff_types(buff);
    let applies_to_all = all_materials(buff);
    let scope = if applies_to_all { "all" } else { types.first().map_or("", String::as_str) };
    if let Some(factor) = probability_factor(description, ctx) {
        if let Some((_, tail)) = description.split_once("原始心情消耗为") {
            if let Some(cost) = first_tag_number(tail, "<@cc.kw>") {
                let key = (ap_raw(cost) as i64).to_string();
                if applies_to_all {
                    out["apRate"]["all"][&key] = json_number(factor);
                } else {
                    for target in &types {
                        out["apRate"][target][&key] = json_number(factor);
                    }
                }
            }
        } else {
            for target in &types {
                let current = out["rate"][target].as_f64().unwrap_or(1.0);
                out["rate"][target] = json_number((current * factor * 100.0).round() / 100.0);
            }
        }
    }
    if description.contains("减免龙门币消耗") {
        for target in &types {
            out["goldFree"][target.as_str()] = json!(1);
        }
    }
    if description.contains("次加工没有产出副产品") {
        if let Some(pace) = tag_number_before(description, "次加工没有产出副产品", "<@cc.vup>")
        {
            out["recovery"] =
                json!({"type": scope, "pace": pace.round() as i64, "recover": 0});
        }
        return;
    }
    let rule = if fixed_ap_cost {
        parse_cost_rule(description, &buff.buff_id, true, ctx)
    } else {
        legacy_display_cost(description)
    };
    let Some(rule) = rule else { return };
    match rule.kind {
        CostRuleKind::Absolute => {
            out["costForce"] = json!({"type": scope, "cost": json_number(ap_raw(rule.amount))});
        }
        CostRuleKind::Divide => {
            out["costDevide"] = json!({
                "type": scope,
                "limit": ap_raw(rule.need).round() as i64,
                "denominator": json_number(rule.amount),
            });
        }
        CostRuleKind::Delta if rule.threshold => {
            out["costRe"] = json!({
                "type": scope,
                "from": ap_raw(rule.need).round() as i64,
                "change": json_number(ap_raw(rule.amount)),
            });
        }
        CostRuleKind::Delta => {
            out["cost"] = json!({
                "type": scope,
                "limit": ap_raw(rule.need).round() as i64,
                "reduction": json_number(ap_raw(rule.amount.abs())),
            });
        }
    }
}

// 旧展示按指定标签读取数值。
fn legacy_display_cost(description: &str) -> Option<CostRule> {
    if let Some((_, rest)) = description.split_once("心情消耗恒定为") {
        return Some(CostRule {
            kind: CostRuleKind::Absolute,
            amount: first_tag_number(rest, "<@cc.vup>")?,
            need: 0.0,
            threshold: false,
        });
    }
    if let Some((_, rest)) = description.split_once("全部除以") {
        return Some(CostRule {
            kind: CostRuleKind::Divide,
            amount: first_tag_number(rest, "<@cc.vup>")?,
            need: tag_number_before(description, "以上", "<@cc.kw>")?,
            threshold: true,
        });
    }
    let (_, cost) = description.split_once("心情消耗为")?;
    let (condition, change) = cost.split_once("全部")?;
    Some(CostRule {
        kind: CostRuleKind::Delta,
        need: first_tag_number(cost, "<@cc.kw>")?,
        threshold: condition.contains("以上"),
        amount: first_tag_number(change, "<@cc.vup>")
            .or_else(|| first_tag_number(change, "<@cc.vdown>"))?,
    })
}

pub(crate) fn workshop_operator(state: &mut PlayerState, slot: &str) -> Option<(i64, Operator, f64)> {
    crate::construction::completed_room_level(state, slot, WORKSHOP_ROOM).filter(|level| *level > 0)?;
    let inst = crate::room::room_members(state, slot).next()?;
    let key = inst.to_string();
    let operator = Operator::read(state, &key)?;
    let ap = crate::mood::read_building_ap(state, &key).unwrap_or(0.0);
    Some((inst, operator, ap))
}

fn workshop_buff_for(
    package: &Package,
    buffs: Vec<ActiveBuff>,
    fixed_ap_cost: bool,
    formula_wire: bool,
    active_bonus: Value,
    ctx: &WorkshopProbContext,
) -> Value {
    let mut out = neutral_workshop_buff();
    let mut scoped = Vec::new();
    for buff in buffs {
        if scoped_outputs(&buff.buff_id).is_some() {
            scoped.push(buff);
        } else {
            project_buff(&mut out, &buff, fixed_ap_cost, ctx);
        }
    }
    if formula_wire && !scoped.is_empty() {
        project_formula_buffs(&mut out, package, &scoped);
    }
    out["activeBonus"] = active_bonus;
    out
}

fn project_formula_buffs(out: &mut Value, package: &Package, buffs: &[ActiveBuff]) {
    let catalog = WorkshopCatalog::load(package);
    let mut formulas: Vec<_> = catalog.formulas.values()
        .filter(|formula| buffs.iter().any(|buff| skill_matches_item(buff, formula)))
        .collect();
    formulas.sort_by(|a, b| a.formula_id.cmp(&b.formula_id));
    let mut costs = Vec::new();
    let mut rates = Vec::new();
    for formula in formulas {
        let delta = effective_ap_cost(buffs, formula) - formula.ap_cost;
        if delta != 0 {
            costs.push((formula.formula_id.as_str(), delta));
        }
        if !formula.extra_outcome_group.is_empty() {
            let rate = extra_outcome_multiplier(buffs, formula, &WorkshopProbContext::default());
            if rate.is_finite() && rate > 1.0 {
                rates.push(json!({"fid": formula.formula_id, "rate": json_number(rate)}));
            }
        }
    }
    // 客户端 CostFormula 仅有一个共享 reduction，不能合并两个不同减免。
    if let Some(delta) = costs.first().map(|(_, delta)| *delta) {
        if costs.iter().all(|(_, value)| *value == delta) {
            let ids: Vec<_> = costs.into_iter().map(|(id, _)| id).collect();
            out["costFormula"] = json!({"formulaIds": ids, "reduction": delta});
        }
    }
    out["frate"] = Value::Array(rates);
}

fn all_materials(buff: &ActiveBuff) -> bool {
    ["F_BUILDING", "F_EVOLVE", "F_ASC", "F_SKILL"].iter().all(|target| {
        buff.targets.iter().any(|actual| actual.eq_ignore_ascii_case(target))
    })
}

fn active_bonus_projection(
    package: &Package,
    char_id: &str,
    buffs: &[ActiveBuff],
) -> Value {
    let catalog = WorkshopCatalog::load(package);
    let Some(bonus_ids) = catalog.bonus.get(char_id) else {
        return json!({});
    };
    let mut projected = serde_json::Map::new();
    for bonus_id in bonus_ids {
        let Some(skill) = charge_skill(bonus_id) else { continue };
        let active = buffs.iter().any(|buff| {
            buff_group_key(&buff.buff_id) == skill.group && all_materials(buff)
        });
        if !active {
            continue;
        }
        projected
            .entry(skill.group.to_string())
            .or_insert_with(|| json!({}))[bonus_id] = json!([{
            "formulaType": "all",
            "apCond": skill.ap.end(),
            "bonusNeed": ws_bonus_threshold(bonus_id),
        }]);
    }
    Value::Object(projected)
}

pub fn apply_workshop_projection(state: &mut PlayerState, package: &Package) -> RuleResult<usize> {
    let slot_keys = state
        .object_keys(&["building", "rooms", WORKSHOP_ROOM])
        .unwrap_or_default();
    let fixed_ap_cost = fixed_workshop_ap_cost_enabled(state);
    let decode_bonus = crate::workshop::synthesis::workshop_bonus_decode_enabled(state);
    let charge_projection = fixed_workshop_charge_enabled(state) || decode_bonus;
    let formula_wire = FORMULA_WIRE.enabled(state);
    let mut any_charge_skill = false;
    let mut changed = 0_usize;
    for slot_id in slot_keys {
        let projection = if let Some((_, operator, _)) = workshop_operator(state, &slot_id)
            .filter(|(_, _, ap)| *ap > 0.0)
        {
            let buffs = operator.buffs(package, WORKSHOP_ROOM, false);
            let ctx = buff_context(state, package, &buffs)?;
            let active_bonus = if charge_projection {
                active_bonus_projection(package, &operator.id, &buffs)
            } else {
                json!({})
            };
            any_charge_skill |= active_bonus.as_object().is_some_and(|value| !value.is_empty());
            workshop_buff_for(package, buffs, fixed_ap_cost, formula_wire, active_bonus, &ctx)
        } else {
            neutral_workshop_buff()
        };
        let path = ["building", "rooms", WORKSHOP_ROOM, slot_id.as_str(), "buff"];
        if state.get(&path).as_ref() != Some(&projection) {
            state.set_value(&path, projection)?;
            changed += 1;
        }
    }
    if charge_projection {
        let path = ["building", "status", "workshop", "bonusActive"];
        changed += usize::from(state.set_i64(&path, i64::from(any_charge_skill))?);
    }
    Ok(changed)
}
