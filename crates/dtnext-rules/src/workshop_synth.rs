//! 加工站合成（`/building/workshopSynthesis`）：配方解锁 + 配方级心情/龙门币成本修正 + 消耗与产出。
//!
//! 语义对齐 DoctorateTs `app/game/modules/building/logic/manufacture.ts#workshopSynthesis`
//! 与 `workshop-cost.ts`（Apache 校准）：
//! - 配方来自内容包 `building_data.WorkshopFormulas`（68 条）：`ItemId/Count`、`GoldCost`（合成手续费）、
//!   `ApCost`（每次合成的心情消耗，raw AP，1 点 = 360000）、`BuffType`（W_BUILDING/W_EVOLVE/W_ASC/W_SKILL）、
//!   `Costs`（材料，GOLD 走 `status.gold`）、`RequireRooms`（房间类型位标志 + 曾达等级 + 房间数）、
//!   `RequireStages`（关卡通关星数）。
//! - 合成次数按「可承担次数」钳制：材料 / 金币 / 手续费 / 进驻干员心情，任一项不足就少合成；
//!   `times <= 0` 或一条都合不起 → no-op（返回 `results: null` 且无状态变化）。
//! - 心情消耗修正（`workshop-cost.ts`）：`心情消耗恒定为 N`（绝对值覆盖）、`心情消耗为 N 的配方全部 ±X`、
//!   `心情消耗为 N 以上的配方全部 ±X`、`心情消耗为 N 以上的配方全部除以 D`；同组（buffId 去 `[xxx]` 后缀）
//!   取更高档，`targets`（F_*）与配方 `BuffType`（W_*）逐条比对。`减免龙门币消耗` → 手续费归零。
//! - 无进驻干员 / 干员涣散（`ap <= 0`）时技能不生效、也不扣心情（与参考实现一致）。
//!
//! 本切片未实现（参考实现有、这里记录偏离）：副产物概率与 `ws_bonus` 蓄力（引入随机数，需要先把
//! 结果写进 WAL 才能重放）、`workshop_formula_recovery` 心情恢复计数、`workshop_formula_drop` 固定档位、
//! 任务事件。合成主产物与消耗是确定性的，因此 WAL 只记 `{formulaId, times}`，重放逐字重算。

use std::collections::HashMap;

use dtnext_data::{record::Record, Package};
use dtnext_state::PlayerState;

use crate::construction::{room_type_flag, ITEM_TYPE_GOLD};
use crate::mood::{active_buffs, buff_group_key, MOOD_AP_PER_POINT};
use crate::workshop::to_buff_type;
use crate::{ActiveBuff, RuleError};

const BUILDING_TABLE: &str = "building_data";
const WORKSHOP_FORMULAS_FIELD: &str = "WorkshopFormulas";
const WORKSHOP_ROOM: &str = "WORKSHOP";

/// 配方的一条材料成本（ItemBundle）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaCost {
    pub id: String,
    /// ItemType 序号；GOLD 是 4。
    pub ty: i64,
    pub count: i64,
}

/// 配方解锁的房间要求（RoomId 是 RoomType 位标志）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockRoom {
    pub room_flag: i64,
    pub room_level: i64,
    pub room_count: i64,
}

/// 配方解锁的关卡要求（通关星数 >= rank）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockStage {
    pub stage_id: String,
    pub rank: i64,
}

/// 一条加工配方（只保留合成结算需要的字段）。
#[derive(Debug, Clone, PartialEq)]
pub struct WorkshopFormula {
    pub formula_id: String,
    pub item_id: String,
    /// 每次合成的产物数量。
    pub count: i64,
    /// 每次合成的龙门币手续费。
    pub gold_cost: i64,
    /// 每次合成的心情消耗（raw AP）。
    pub ap_cost: i64,
    /// W_* 配方类型（W_BUILDING / W_EVOLVE / W_ASC / W_SKILL）。
    pub buff_type: String,
    pub costs: Vec<FormulaCost>,
    pub require_rooms: Vec<UnlockRoom>,
    pub require_stages: Vec<UnlockStage>,
}

/// 读入全部加工配方；内容包缺失/损坏时返回空表（调用方按未知配方 no-op）。
pub fn load_workshop_formulas(package: &Package) -> HashMap<String, WorkshopFormula> {
    let mut out = HashMap::new();
    let Some(table) = package.table(BUILDING_TABLE) else {
        return out;
    };
    let Some(container) = table.containers.get(WORKSHOP_FORMULAS_FIELD) else {
        return out;
    };
    let Some(class_name) = container.class.as_deref() else {
        return out;
    };
    let Some(class) = package.schema.class(class_name) else {
        return out;
    };
    let Some(index) = table.indexes.get(WORKSHOP_FORMULAS_FIELD) else {
        return out;
    };
    let Some(fbo) = table.fbo.as_ref() else {
        return out;
    };
    for (key, offset) in index.iter() {
        let Some(record) = Record::new(fbo, offset as usize, class, &package.schema) else {
            continue;
        };
        if let Some(formula) = parse_formula(&record) {
            out.insert(formula.formula_id.clone(), formula);
        } else if let Ok(key) = std::str::from_utf8(key) {
            tracing::warn!(formula_id = key, "skip malformed workshop formula");
        }
    }
    out
}

fn parse_formula(record: &Record<'_>) -> Option<WorkshopFormula> {
    let formula_id = record.str("FormulaId")?.to_string();
    let item_id = record.str("ItemId")?.to_string();
    let mut costs = Vec::new();
    if let Some(list) = record.list("Costs") {
        for i in 0..list.len() {
            let Some(bundle) = list.table(i) else {
                continue;
            };
            let Some(id) = bundle.str("Id") else {
                continue;
            };
            costs.push(FormulaCost {
                id: id.to_string(),
                ty: bundle.i64("Type").unwrap_or(0),
                count: bundle.i64("Count").unwrap_or(0),
            });
        }
    }
    let mut require_rooms = Vec::new();
    if let Some(list) = record.list("RequireRooms") {
        for i in 0..list.len() {
            let Some(item) = list.table(i) else {
                continue;
            };
            require_rooms.push(UnlockRoom {
                room_flag: item.i64("RoomId").unwrap_or(0),
                room_level: item.i64("RoomLevel").unwrap_or(1),
                room_count: item.i64("RoomCount").unwrap_or(1),
            });
        }
    }
    let mut require_stages = Vec::new();
    if let Some(list) = record.list("RequireStages") {
        for i in 0..list.len() {
            let Some(item) = list.table(i) else {
                continue;
            };
            let Some(stage_id) = item.str("StageId") else {
                continue;
            };
            require_stages.push(UnlockStage {
                stage_id: stage_id.to_string(),
                rank: item.i64("Rank").unwrap_or(2),
            });
        }
    }
    Some(WorkshopFormula {
        formula_id,
        item_id,
        count: record.i64("Count").unwrap_or(1),
        gold_cost: record.i64("GoldCost").unwrap_or(0),
        ap_cost: record.i64("ApCost").unwrap_or(0),
        buff_type: record.str("BuffType").unwrap_or("W_BUILDING").to_string(),
        costs,
        require_rooms,
        require_stages,
    })
}

/// 房间类型的「当前数量 / 曾达最高等级」快照（配方解锁判定用）。
#[derive(Debug, Clone, Default)]
struct RoomSnapshot {
    counts: HashMap<i64, i64>,
    max_levels: HashMap<i64, i64>,
}

fn room_snapshot(state: &mut PlayerState) -> RoomSnapshot {
    let mut snapshot = RoomSnapshot::default();
    if let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) {
        for slot_id in slot_ids {
            let Some(room_id) = state.get_str(&["building", "roomSlots", &slot_id, "roomId"]) else {
                continue;
            };
            let Some(flag) = room_type_flag(&room_id) else {
                continue;
            };
            *snapshot.counts.entry(flag).or_insert(0) += 1;
            let level = state
                .get_i64(&["building", "roomSlots", &slot_id, "level"])
                .unwrap_or(0);
            let best = snapshot.max_levels.entry(flag).or_insert(0);
            if level > *best {
                *best = level;
            }
        }
    }
    // 本端扩展字段：建造/升级时写入的「曾达最高等级」（降级不回退）。
    if let Some(room_ids) = state.object_keys(&["building", "maxLevelReached"]) {
        for room_id in room_ids {
            let Some(flag) = room_type_flag(&room_id) else {
                continue;
            };
            let reached = state
                .get_i64(&["building", "maxLevelReached", &room_id])
                .unwrap_or(0);
            let best = snapshot.max_levels.entry(flag).or_insert(0);
            if reached > *best {
                *best = reached;
            }
        }
    }
    snapshot
}

/// 配方解锁：房间类型曾达等级 / 房间数 + 关卡通关星数（`unlocks.ts#isFormulaUnlocked`）。
pub fn formula_unlocked(state: &mut PlayerState, formula: &WorkshopFormula) -> bool {
    let snapshot = room_snapshot(state);
    for req in &formula.require_rooms {
        let reached = snapshot.max_levels.get(&req.room_flag).copied().unwrap_or(0);
        if reached < req.room_level {
            return false;
        }
        let count = snapshot.counts.get(&req.room_flag).copied().unwrap_or(0);
        if count < req.room_count {
            return false;
        }
    }
    for req in &formula.require_stages {
        let stars = state
            .get_i64(&["dungeon", "stages", &req.stage_id, "state"])
            .unwrap_or(0);
        if stars < req.rank {
            return false;
        }
    }
    true
}

/// 1 点心情 = 360000 raw AP（`manpowerDisplayFactor`）。
const AP_PER_POINT: i64 = MOOD_AP_PER_POINT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CostRuleKind {
    /// 心情消耗恒定为 N 点。
    Absolute,
    /// N 点档（或 N 点以上）±X 点。
    Delta,
    /// N 点档（或 N 点以上）÷D。
    Divide,
}

#[derive(Debug, Clone, PartialEq)]
struct CostRule {
    kind: CostRuleKind,
    /// 触发档位（点）；Absolute 忽略。
    need: f64,
    /// 是否为「N 以上」阈值档。
    threshold: bool,
    /// Delta 的带符号增量 / Divide 的除数 / Absolute 的目标点数。
    amount: f64,
    /// 同组取最高用的组名（buffId 去 `[xxx]` 后缀）。
    group: String,
}

/// 锚点之后第一个 `<@cc.…>` 标签里的数值（标签内文本到下一个 `<` 为止）。
fn tag_number_after(text: &str, anchor: &str) -> Option<f64> {
    let start = text.find(anchor)? + anchor.len();
    let rest = &text[start..];
    let tag_at = rest.find("<@cc.")?;
    let after_tag = &rest[tag_at..];
    let close = after_tag.find('>')?;
    let inner = &after_tag[close + 1..];
    let end = inner.find('<')?;
    inner[..end].trim().parse::<f64>().ok()
}

/// 锚点到「的配方」/「全部」之间的片段（判「以上」阈值用）。
fn clause_between<'a>(text: &'a str, anchor: &str) -> Option<&'a str> {
    let start = text.find(anchor)? + anchor.len();
    let rest = &text[start..];
    let end = rest
        .find("的配方")
        .or_else(|| rest.find("全部"))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// 解析单条技能描述为配方成本修正规则；非成本类返回 None。
fn parse_cost_rule(description: &str, buff_id: &str) -> Option<CostRule> {
    let group = buff_group_key(buff_id).to_string();
    if description.contains("心情消耗恒定为") {
        let amount = tag_number_after(description, "心情消耗恒定为")?;
        return Some(CostRule {
            kind: CostRuleKind::Absolute,
            need: 0.0,
            threshold: false,
            amount,
            group,
        });
    }
    let need = tag_number_after(description, "心情消耗为")?;
    let threshold = clause_between(description, "心情消耗为")
        .map(|clause| clause.contains("以上"))
        .unwrap_or(false);
    if description.contains("全部除以") {
        let amount = tag_number_after(description, "全部除以")?;
        return Some(CostRule {
            kind: CostRuleKind::Divide,
            need,
            threshold,
            amount,
            group,
        });
    }
    if description.contains("全部") {
        let amount = tag_number_after(description, "全部")?;
        return Some(CostRule {
            kind: CostRuleKind::Delta,
            need,
            threshold,
            amount,
            group,
        });
    }
    None
}

/// 适用当前配方的成本修正规则（配方类型过滤 + 同组取更高档）。
fn collect_cost_rules(buffs: &[ActiveBuff], formula: &WorkshopFormula) -> Vec<CostRule> {
    let mut by_group: HashMap<String, CostRule> = HashMap::new();
    for buff in buffs {
        if !buff.targets.is_empty()
            && !buff
                .targets
                .iter()
                .any(|target| to_buff_type(target) == formula.buff_type)
        {
            continue;
        }
        if buff.description.contains("宿舍内每有") {
            continue;
        }
        let Some(rule) = parse_cost_rule(&buff.description, &buff.buff_id) else {
            continue;
        };
        let better = match by_group.get(&rule.group) {
            None => true,
            Some(prev) => match (rule.kind, prev.kind) {
                (CostRuleKind::Absolute, CostRuleKind::Absolute) => rule.need > prev.need,
                (CostRuleKind::Absolute, _) => true,
                (_, CostRuleKind::Absolute) => false,
                _ => rule.need > prev.need,
            },
        };
        if better {
            by_group.insert(rule.group.clone(), rule);
        }
    }
    by_group.into_values().collect()
}

/// 每次合成的有效心情消耗（raw AP，>= 0）。
pub fn effective_ap_cost(buffs: &[ActiveBuff], formula: &WorkshopFormula) -> i64 {
    let base = formula.ap_cost.max(0);
    let rules = collect_cost_rules(buffs, formula);
    if rules.is_empty() {
        return base;
    }
    let absolute: Vec<f64> = rules
        .iter()
        .filter(|rule| rule.kind == CostRuleKind::Absolute)
        .map(|rule| rule.amount)
        .collect();
    if !absolute.is_empty() {
        // 「心情消耗恒定为 N」：取最有利（最小）的固定值。
        let points = absolute.iter().cloned().fold(f64::INFINITY, f64::min);
        return ((points * AP_PER_POINT as f64).round() as i64).max(0);
    }
    let mut cost = base as f64 / AP_PER_POINT as f64;
    for rule in &rules {
        let meets = if rule.threshold {
            cost >= rule.need
        } else {
            (cost - rule.need).abs() < 1e-9
        };
        if !meets {
            continue;
        }
        match rule.kind {
            CostRuleKind::Delta => cost += rule.amount,
            CostRuleKind::Divide if rule.amount > 0.0 => cost /= rule.amount,
            _ => {}
        }
    }
    ((cost * AP_PER_POINT as f64).round() as i64).max(0)
}

/// 每次合成的有效龙门币手续费（「减免龙门币消耗」→ 0）。
pub fn effective_gold_cost(buffs: &[ActiveBuff], formula: &WorkshopFormula) -> i64 {
    let base = formula.gold_cost.max(0);
    let waived = buffs.iter().any(|buff| {
        if !buff.description.contains("减免龙门币消耗") {
            return false;
        }
        buff.targets.is_empty()
            || buff
                .targets
                .iter()
                .any(|target| to_buff_type(target) == formula.buff_type)
    });
    if waived {
        0
    } else {
        base
    }
}

/// 一次合成结算的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SynthesisOutcome {
    /// 实际合成次数（0 = no-op，调用方回空 delta + `results: null`）。
    pub applied: i64,
    /// 主产物 id（`applied > 0` 时有效）。
    pub item_id: Option<String>,
    /// 每次合成的心情消耗（raw AP）。
    pub ap_cost_per: i64,
    /// 每次合成的龙门币手续费。
    pub gold_cost_per: i64,
}

/// 加工站合成：`/building/workshopSynthesis` 的确定性主体。
///
/// - `times` 必须为正整数，否则 no-op；配方未知/未解锁同样 no-op；
/// - 加工站干员取首个有人 WORKSHOP 槽位的首位干员，心情 > 0 时其技能修正心情与龙门币消耗；
/// - 可合成次数按「材料成本 → 龙门币手续费 → 干员心情」依次钳制；
/// - 通过后扣材料/手续费/心情并加主产物 `count * times`。
pub fn workshop_synthesis(
    state: &mut PlayerState,
    formulas: &HashMap<String, WorkshopFormula>,
    package: &Package,
    formula_id: &str,
    times: i64,
) -> Result<SynthesisOutcome, RuleError> {
    let none = SynthesisOutcome::default();
    if times <= 0 {
        return Ok(none);
    }
    let Some(formula) = formulas.get(formula_id) else {
        return Ok(none);
    };
    if !formula_unlocked(state, formula) {
        return Ok(none);
    }
    // 加工站干员：(inst, charId, level, evolvePhase, ap)。
    let mut workshop_char: Option<(i64, String, i64, i64, i64)> = None;
    if let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) {
        for slot_id in slot_ids {
            let Some(room_id) = state.get_str(&["building", "roomSlots", &slot_id, "roomId"])
            else {
                continue;
            };
            if room_id != WORKSHOP_ROOM {
                continue;
            }
            let Some(members) = state.get(&["building", "roomSlots", &slot_id, "charInstIds"])
            else {
                continue;
            };
            let Some(list) = members.as_array() else {
                continue;
            };
            let Some(inst) = list.iter().filter_map(|value| value.as_i64()).find(|id| *id > 0)
            else {
                continue;
            };
            let inst_key = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", &inst_key, "charId"])
            else {
                continue;
            };
            let level = state
                .get_i64(&["troop", "chars", &inst_key, "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", &inst_key, "evolvePhase"])
                .unwrap_or(0);
            let ap = state
                .get_i64(&["building", "chars", &inst_key, "ap"])
                .unwrap_or(0);
            workshop_char = Some((inst, char_id, level, phase, ap));
            break;
        }
    }
    let (ap_cost_per, gold_cost_per) = match &workshop_char {
        Some((_, char_id, level, phase, ap)) if *ap > 0 => {
            let buffs = active_buffs(package, char_id, *level, *phase, WORKSHOP_ROOM, false);
            (
                effective_ap_cost(&buffs, formula),
                effective_gold_cost(&buffs, formula),
            )
        }
        _ => (formula.ap_cost.max(0), formula.gold_cost.max(0)),
    };
    // 依次用材料、手续费、心情钳制可合成次数。
    let mut affordable = times;
    for cost in &formula.costs {
        let per = cost.count.max(0);
        if per <= 0 {
            continue;
        }
        let have = if cost.ty == ITEM_TYPE_GOLD {
            state.get_i64(&["status", "gold"]).unwrap_or(0)
        } else {
            state.inventory_count(&cost.id)
        };
        affordable = affordable.min(have.max(0) / per);
    }
    if gold_cost_per > 0 {
        let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
        affordable = affordable.min(gold.max(0) / gold_cost_per);
    }
    if let Some((_, _, _, _, ap)) = &workshop_char {
        if ap_cost_per > 0 {
            affordable = affordable.min((*ap).max(0) / ap_cost_per);
        }
    }
    if affordable <= 0 {
        return Ok(none);
    }
    // 扣成本。
    for cost in &formula.costs {
        let total = cost.count.max(0) * affordable;
        if total <= 0 {
            continue;
        }
        if cost.ty == ITEM_TYPE_GOLD {
            let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
            state.set_i64(&["status", "gold"], (gold - total).max(0))?;
        } else {
            state.inventory_add(&cost.id, -total)?;
        }
    }
    if gold_cost_per > 0 {
        let fee = gold_cost_per * affordable;
        let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
        state.set_i64(&["status", "gold"], (gold - fee).max(0))?;
    }
    if let Some((inst, _, _, _, ap)) = &workshop_char {
        let cost = ap_cost_per * affordable;
        if cost > 0 {
            let inst_key = inst.to_string();
            state.set_i64(
                &["building", "chars", &inst_key, "ap"],
                (ap - cost).max(0),
            )?;
        }
    }
    let gained = formula.count.max(0) * affordable;
    if gained > 0 {
        state.inventory_add(&formula.item_id, gained)?;
    }
    Ok(SynthesisOutcome {
        applied: affordable,
        item_id: Some(formula.item_id.clone()),
        ap_cost_per,
        gold_cost_per,
    })
}
