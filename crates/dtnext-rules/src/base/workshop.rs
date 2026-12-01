//! 加工站房间 buff 线格式投影（`rooms.WORKSHOP[slotId].buff`）。
//!
//! 官方由服务端把技能效果算好下发（副产品概率倍率 / 配方心情消耗修正 / 龙门币减免 /
//! 心情恢复），客户端据此展示。此前本端从不写该字段，客户端只能看到默认值。
//!
//! 字段与中性值取自真实官服存档 `data/user/databases/1.json`（`rooms.WORKSHOP.slot_32.buff`）：
//! `rate` 是**倍率**（中性 1）、`goldFree` 中性含 `W_EVOLVE: 0`、`apRate` 中性为
//! `{all: {"2880000": 1}}`、`costFormula` 为 `null`、`fFix` 为 `{asRarity: {}}`。
//! 技能族 → 字段的映射与参考实现 `app/game/modules/building/workshop-buff.ts` 一致：
//! - `副产品的产出概率提升 X%`（子句内不含「每」）→ `rate[W_*] = 倍率 × (1 + X/100)`；
//! - `减免龙门币消耗` → `goldFree[W_*] = 1`；
//! - `每 N 次加工没有产出副产品…恢复自身一次心情` → `recovery {type, pace: N, recover: 0}`；
//! - `相应配方的心情消耗恒定为 X` → `costForce {type, cost: X}`；
//! - `心情消耗为 N 以上的配方全部除以 X` → `costDevide {type, limit: N, denominator: X}`；
//! - `心情消耗为 N 的配方全部 ±X`（无「以上」）→ `cost {type, limit: N, reduction: |X|}`；
//! - `心情消耗为 N 以上的配方全部 ±X` → `costRe {type, from: N, change: X}`。
//! - 九色鹿「因果/业报」→ `activeBonus` 的 `apCond` / `bonusNeed` 配置；计数仍保存在
//!   `building.status.workshop.bonus`，不写入房间 buff。
//!
//! 线格式的 `limit` / `from` / `reduction` / `change` / `cost` 均为 **raw AP**
//! （360000/点）：客户端直接用 `Formula.moodCost`（内容包 `ApCost`，raw AP）比较
//! `limit` / `from`；真实官服档 `account_syncStatus_res_1008` 的
//! `costRe {type:"W_SKILL", from:720000, change:-360000}` 也是 2 点 / -1 点的 raw AP。
//! 合成解析器内部仍以点为单位，投影时统一换算。
//!
//! 配方限定技能从合成规则派生 `costFormula`（有符号 raw AP）与 `frate`（中性为 1）。
//! 条件技能依旧由合成规则处理。当前 PC DTO 未消费 `fFix`，保留旧档的中性形状，不写伪造值。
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

/// 中性投影（无进驻干员/无相关技能时与官方默认结构一致）。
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

/// `F_EVOLVE` → `W_EVOLVE`（官方配方 buffType 命名）。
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

/// 关键词之后的同一子句（到 `，,；;。` 或换行为止）。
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

/// 标签 `<@cc.vup>` / `<@cc.vdown>` / `<@cc.kw>` 内的数值（按出现顺序）。
fn first_tag_number(text: &str, tag: &str) -> Option<f64> {
    let start = text.find(tag)? + tag.len();
    let rest = &text[start..];
    let end = rest.find('<')?;
    parse_number(&rest[..end])
}

/// `anchor` 之前最近的 `tag` 标签数值。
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

/// `description` 里第一个带 `%` 的数值标签（返回小数，`vup` 正/`vdown` 负）。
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

/// 单条技能对投影的贡献（就地修改 `out`）。
fn project_buff(out: &mut Value, buff: &ActiveBuff, fixed_ap_cost: bool) {
    let description = buff.description.as_str();
    let types = buff_types(buff);
    let first_type = types.first().cloned().unwrap_or_default();
    // 副产物概率倍率（条件/计数型另在结算处理，这里只投影固定值）。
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
    // 龙门币手续费减免。
    if description.contains("减免龙门币消耗") {
        for target in &types {
            out["goldFree"][target.as_str()] = json!(1);
        }
    }
    // 心情恢复（每 N 次加工没有产出副产品，恢复一次心情）。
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
    // 以下旧解析仅供未启用修正的状态/WAL 重放，保留历史投影。
    // 心情消耗恒定为 X。
    if description.contains("心情消耗恒定为") {
        if let Some(cost) = first_tag_number(
            &description[description.find("心情消耗恒定为").unwrap_or(0)..],
            "<@cc.vup>",
        ) {
            out["costForce"] = json!({"type": first_type, "cost": json_number(ap_raw(cost))});
        }
        return;
    }
    // 以上配方全部除以 X（先于 ±change 判断）。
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
    // 心情消耗为 N 的配方全部 ±X（无「以上」）。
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

/// 无状态工具入口，按旧选档生成加工站投影（无相关技能 = 中性结构）。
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

/// 重算所有加工站槽位的 `rooms.WORKSHOP[slotId].buff`；返回发生写入的槽位数。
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
