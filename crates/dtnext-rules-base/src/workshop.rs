//! 加工站 buff 只供显示，条件技能在合成时求值。客户端以 raw AP 比较成本门槛，投影时每点换算为 360000。
//! 官服存档的 rate 为倍率，activeBonus 只提供配置。PC 未使用 fFix，保留其中性形状。
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::building_skills::{active_buffs_with_slot_selection, buff_group_key};
use crate::workshop_synth::{
    crystal_workshop_skill, effective_ap_cost, extra_outcome_multiplier,
    fixed_workshop_ap_cost_enabled, fixed_workshop_charge_enabled, iron_group_workshop_skill,
    load_workshop_bonus, load_workshop_formulas, parse_cost_rule, ws_bonus_threshold, CostRuleKind,
    WorkshopProbContext,
};
use crate::{ActiveBuff, RuleError};

const WORKSHOP_ROOM: &str = "WORKSHOP";
const FORMULA_WIRE: &[&str] = &["building", "workshopFormulaWireSince"];

pub fn formula_wire_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, FORMULA_WIRE).is_some()
}

pub fn enable_formula_wire(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, FORMULA_WIRE, now)?;
    Ok(())
}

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

fn clause_after<'a>(description: &'a str, anchor: &str) -> Option<&'a str> {
    let start = description.find(anchor)? + anchor.len();
    let rest = &description[start..];
    let end = rest
        .char_indices()
        .find(|(_, c)| matches!(c, '，' | ',' | '；' | ';' | '。' | '\n'))
        .map(|(i, _)| i)
        .unwrap_or(rest.len());
    Some(&rest[..end])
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

fn first_percent(text: &str) -> Option<f64> {
    let mut from = 0;
    while let Some(offset) = text[from..].find("<@cc.") {
        let start = from + offset;
        let rest = &text[start..];
        let tag_end = rest.find('>')? + 1;
        let tag = &rest[..tag_end];
        let negative = tag.contains("vdown");
        let body = &rest[tag_end..];
        let number_end = body.find('<')?;
        let raw = &body[..number_end];
        if raw.trim().ends_with('%') {
            let value = parse_number(raw)?;
            return Some(if negative {
                -value / 100.0
            } else {
                value / 100.0
            });
        }
        from = start + tag_end + number_end;
    }
    None
}

fn project_buff(out: &mut Value, buff: &ActiveBuff, fixed_ap_cost: bool) {
    let description = buff.description.as_str();
    let types = buff_types(buff);
    let first_type = types.first().cloned().unwrap_or_default();
    if let Some(clause) = clause_after(description, "副产品的产出概率") {
        if !clause.contains('每') && !(fixed_ap_cost && crystal_workshop_skill(&buff.buff_id)) {
            if let Some(percent) = first_percent(clause) {
                for target in &types {
                    let path = ["rate", target.as_str()];
                    let current = out
                        .pointer(&format!("/rate/{target}"))
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0);
                    let next = (current * (1.0 + percent) * 100.0).round() / 100.0;
                    out[path[0]][path[1]] = json_number(next);
                }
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
                json!({"type": first_type, "pace": pace.round() as i64, "recover": 0});
        }
        return;
    }
    if fixed_ap_cost && !description.contains("宿舍内每有") {
        // 配方专属成本不能用只有单一配方类型的成本字段表达；宿舍投影保留旧路径。
        if crystal_workshop_skill(&buff.buff_id) {
            return;
        }
        let Some(rule) = parse_cost_rule(description, &buff.buff_id, true) else {
            return;
        };
        match rule.kind {
            CostRuleKind::Absolute => {
                out["costForce"] = json!({"type": first_type, "cost": json_number(ap_raw(rule.amount))});
            }
            CostRuleKind::Divide => {
                out["costDevide"] = json!({
                    "type": first_type,
                    "limit": ap_raw(rule.need).round() as i64,
                    "denominator": json_number(rule.amount),
                });
            }
            CostRuleKind::Delta if rule.threshold => {
                out["costRe"] = json!({
                    "type": first_type,
                    "from": ap_raw(rule.need).round() as i64,
                    "change": json_number(ap_raw(rule.amount)),
                });
            }
            CostRuleKind::Delta => {
                out["cost"] = json!({
                    "type": first_type,
                    "limit": ap_raw(rule.need).round() as i64,
                    "reduction": json_number(ap_raw(rule.amount.abs())),
                });
            }
        }
        return;
    }
    if description.contains("心情消耗恒定为") {
        if let Some(cost) = first_tag_number(
            &description[description.find("心情消耗恒定为").unwrap_or(0)..],
            "<@cc.vup>",
        ) {
            out["costForce"] = json!({"type": first_type, "cost": json_number(ap_raw(cost))});
        }
        return;
    }
    if description.contains("全部除以") {
        let denominator = first_tag_number(
            &description[description.find("全部除以").unwrap_or(0)..],
            "<@cc.vup>",
        );
        let limit = tag_number_before(description, "以上", "<@cc.kw>");
        if let (Some(denominator), Some(limit)) = (denominator, limit) {
            out["costDevide"] = json!({
                "type": first_type,
                "limit": ap_raw(limit).round() as i64,
                "denominator": json_number(denominator),
            });
        }
        return;
    }
    if let Some(exact) = description.find("心情消耗为") {
        let limit = first_tag_number(&description[exact..], "<@cc.kw>");
        let change_at = description[exact..].find("全部").map(|i| i + exact);
        if let (Some(limit), Some(change_at)) = (limit, change_at) {
            let between = &description[exact..change_at];
            let change = first_tag_number(&description[change_at..], "<@cc.vup>")
                .or_else(|| first_tag_number(&description[change_at..], "<@cc.vdown>"));
            if let Some(change) = change {
                if between.contains("以上") {
                    out["costRe"] = json!({
                        "type": first_type,
                        "from": ap_raw(limit).round() as i64,
                        "change": json_number(ap_raw(change)),
                    });
                } else {
                    out["cost"] = json!({
                        "type": first_type,
                        "limit": ap_raw(limit).round() as i64,
                        "reduction": json_number(ap_raw(change.abs())),
                    });
                }
            }
        }
    }
}

pub fn workshop_buff_for(package: &Package, char_id: &str, level: i64, phase: i64) -> Value {
    workshop_buff_for_with_slot_selection(package, char_id, level, phase, false, false, false, json!({}))
}

fn workshop_buff_for_with_slot_selection(
    package: &Package,
    char_id: &str,
    level: i64,
    phase: i64,
    highest_per_slot: bool,
    fixed_ap_cost: bool,
    formula_wire: bool,
    active_bonus: Value,
) -> Value {
    let mut out = neutral_workshop_buff();
    let buffs = active_buffs_with_slot_selection(
        package,
        char_id,
        level,
        phase,
        WORKSHOP_ROOM,
        false,
        highest_per_slot,
    );
    let mut scoped = Vec::new();
    for buff in buffs {
        if formula_wire && (crystal_workshop_skill(&buff.buff_id) || iron_group_workshop_skill(&buff.buff_id)) {
            scoped.push(buff);
        } else {
            project_buff(&mut out, &buff, fixed_ap_cost);
        }
    }
    if !scoped.is_empty() {
        project_formula_buffs(&mut out, package, &scoped);
    }
    out["activeBonus"] = active_bonus;
    out
}

fn project_formula_buffs(out: &mut Value, package: &Package, buffs: &[ActiveBuff]) {
    let mut formulas: Vec<_> = load_workshop_formulas(package).into_values()
        .filter(|formula| matches!(formula.item_id.as_str(), "31033" | "31034" | "30145" | "30043"))
        .collect();
    formulas.sort_by(|a, b| a.formula_id.cmp(&b.formula_id));
    let mut costs = Vec::new();
    let mut rates = Vec::new();
    for formula in formulas {
        let delta = effective_ap_cost(buffs, &formula) - formula.ap_cost;
        if delta != 0 {
            costs.push((formula.formula_id.clone(), delta));
        }
        if !formula.extra_outcome_group.is_empty() {
            let rate = extra_outcome_multiplier(buffs, &formula, &WorkshopProbContext::default());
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

fn active_bonus_projection(
    package: &Package,
    char_id: &str,
    level: i64,
    phase: i64,
    highest_per_slot: bool,
    decode_bonus: bool,
) -> Value {
    let mut bonuses = if decode_bonus {
        load_workshop_bonus(package)
    } else {
        crate::workshop_synth::load_workshop_bonus_legacy(package)
    };
    let Some(bonus_ids) = bonuses.remove(char_id) else {
        return json!({});
    };
    let buffs = active_buffs_with_slot_selection(
        package,
        char_id,
        level,
        phase,
        WORKSHOP_ROOM,
        false,
        highest_per_slot,
    );
    let mut projected = serde_json::Map::new();
    for bonus_id in bonus_ids {
        let (skill, ap_cond) = match bonus_id.as_str() {
            "ws_bonus1_40" => (
                "workshop_formula_bonus1",
                4 * crate::mood::MOOD_AP_PER_POINT,
            ),
            "ws_bonus2_80" => (
                "workshop_formula_bonus2",
                8 * crate::mood::MOOD_AP_PER_POINT,
            ),
            _ => continue,
        };
        let active = buffs.iter().any(|buff| {
            buff_group_key(&buff.buff_id) == skill
                && ["F_BUILDING", "F_EVOLVE", "F_ASC", "F_SKILL"]
                    .iter()
                    .all(|target| {
                        buff.targets
                            .iter()
                            .any(|actual| actual.eq_ignore_ascii_case(target))
                    })
        });
        if !active {
            continue;
        }
        projected
            .entry(skill.to_string())
            .or_insert_with(|| json!({}))[bonus_id] = json!([{
            "formulaType": "all",
            "apCond": ap_cond,
            "bonusNeed": ws_bonus_threshold(&bonus_id),
        }]);
    }
    Value::Object(projected)
}

pub fn apply_workshop_projection(
    state: &mut PlayerState,
    package: &Package,
) -> Result<usize, RuleError> {
    let slot_keys = state
        .object_keys(&["building", "rooms", WORKSHOP_ROOM])
        .unwrap_or_default();
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    let fixed_ap_cost = fixed_workshop_ap_cost_enabled(state);
    let decode_bonus = crate::workshop_synth::workshop_bonus_decode_enabled(state);
    let charge_projection = fixed_workshop_charge_enabled(state) || decode_bonus;
    let formula_wire = formula_wire_enabled(state);
    let mut any_charge_skill = false;
    let mut changed = 0_usize;
    for slot_id in slot_keys {
        let stationed = state
            .get(&["building", "roomSlots", slot_id.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .map(|ids| ids.iter().filter_map(|id| id.as_i64()).find(|id| *id > 0))
            .flatten();
        let projection = match stationed {
            Some(inst) => {
                let key = inst.to_string();
                match state.get_str(&["troop", "chars", key.as_str(), "charId"]) {
                    Some(char_id) => {
                        let level = state
                            .get_i64(&["troop", "chars", key.as_str(), "level"])
                            .unwrap_or(1);
                        let phase = state
                            .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
                            .unwrap_or(0);
                        let working = crate::mood::read_building_ap(state, &key).unwrap_or(0.0) > 0.0;
                        let active_bonus = if charge_projection && (!decode_bonus || working) {
                            active_bonus_projection(
                                package,
                                &char_id,
                                level,
                                phase,
                                highest_per_slot,
                                decode_bonus,
                            )
                        } else {
                            json!({})
                        };
                        any_charge_skill |= active_bonus
                            .as_object()
                            .is_some_and(|value| !value.is_empty());
                        workshop_buff_for_with_slot_selection(
                            package,
                            &char_id,
                            level,
                            phase,
                            highest_per_slot,
                            fixed_ap_cost,
                            formula_wire,
                            active_bonus,
                        )
                    }
                    None => neutral_workshop_buff(),
                }
            }
            None => neutral_workshop_buff(),
        };
        let path = ["building", "rooms", WORKSHOP_ROOM, slot_id.as_str(), "buff"];
        if state.get(&path) == Some(projection.clone()) {
            continue;
        }
        state
            .set_value(&path, projection)
            .map_err(|err| RuleError::internal(err.to_string()))?;
        changed += 1;
    }
    if charge_projection {
        let path = ["building", "status", "workshop", "bonusActive"];
        let active = i64::from(any_charge_skill);
        if state.get_i64(&path) != Some(active) {
            state
                .set_i64(&path, active)
                .map_err(|err| RuleError::internal(err.to_string()))?;
            changed += 1;
        }
    }
    Ok(changed)
}
