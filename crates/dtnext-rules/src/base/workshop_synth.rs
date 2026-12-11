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
//! - 副产物（B 第十切片补齐）：配方 `ExtraOutcomeRate`（基础概率）× 进驻干员技能倍率
//!   （`副产品的产出概率` 描述，同组取最高后连乘）→ 逐次合成的概率判定；命中后按
//!   `ExtraOutcomeGroup` 的 `Weight` 加权抽一件。`ws_bonus` 蓄力（`WorkshopBonus` 表：
//!   charId → `ws_bonus{tier}_{threshold}`）：未自然产出时按心情消耗积点，当次满额即产出；
//!   `workshop_formula_recovery`（每 N 次没有副产物 → 恢复自身一次配方心情）落在
//!   `rooms.WORKSHOP[slot].statistic.noAddition`；无进驻干员/涣散时不产生副产物或蓄力。
//!   命中副产物后还有 `workshop_formula_drop`：「产出 T{档} 品质的副产品时，副产品必定为 X」——
//!   被抽中的副产物稀有度（`item_table.Items.Rarity`）等于档位时替换成指定物品（物品名按
//!   `item_table.Items.Name` 索引换 itemId，索引缺失则保留原产物）。
//! - 随机性重放：WAL 仍只记 `{formulaId, times}`，随机源由 `(uid, 记录 seq, ts, formulaId, times)`
//!   哈希成固定种子（`SeededRng`）。同一条记录在实时执行与重放时种子相同、前置状态相同 ⇒ 结果一致。
//!   这也意味着**同一玩家同一秒重复同样的合成请求可能得到相同随机结果**——可接受，且不需要把随机结果
//!   写进 WAL。
//!
//! 概率条件项（B 第十二切片）：宿舍心情阈值（`workshop_formula_dorm` 的 4/20/12 点从描述解析）、
//! 资源点加成（`workshop_formula_frost`：情报储备按步长、乌萨斯特饮阈值）、具名干员进驻条件
//! （`workshop_proc_probability&ext`，经 `CharNameIndex` 名字→charId 比对宿舍在岗）。资源点池读官方存档形态
//! 在岗干员技能产出汇总（`resource_points`，含转化）；没有内容包时回退到 `rooms.*.*.buff.point` 存量求和。
//! `workshop_formula_cost2`（概率 + 「N 以上 -X 心情」两段）与 `workshop_formula_cost&dorm`（宿舍心情门槛成本）
//! 都在此实现：后者依版本统计宿舍内低于或不高于描述阈值的干员，达到步长门槛才让成本规则生效。
//! 资源点生产端已接：宿舍人数/等级、自身心情档位、无条件、工程机器人、控制中枢派系计数、每个招募位
//! （办公室等级）、每个术语干员进驻宿舍/活动室以外设施的全局计数（见 `resource_points`）。
//! 仍未实现（参考实现有、这里记录偏离）：`&bd` 后缀技能族——内容包 19 条 `&bd` buff 全部不是 WORKSHOP
//! 配方技能，加工站数据里没有这类倍率实例；其余设施的 `&bd` 消费/条件效果由各设施自身模块处理。
//! 任务事件（workshopSynthesis / WorkshopExBonus）已由分片层在实时与 WAL 重放路径派发（见 dtnext-shard）。

use std::collections::{HashMap, HashSet};
use crate::random::fnv1a_add;

use dtnext_data::{record::Record, Package};
use dtnext_state::PlayerState;

use crate::construction::ITEM_TYPE_GOLD;
use crate::building_skills::{active_buffs_with_slot_selection, buff_group_key, ActiveBuff};
use crate::mood::{
    building_ap_fix_enabled, parse_percent_values, read_building_ap, MAX_AP, MOOD_AP_PER_POINT,
};
use crate::workshop::to_buff_type;
use crate::RuleError;

const BUILDING_TABLE: &str = "building_data";
const WORKSHOP_FORMULAS_FIELD: &str = "WorkshopFormulas";
/// Excel FormulaType 枚举类（`F_EVOLVE` / `F_ASC` / …；勋章按组计数用）。
const FORMULA_TYPE_ENUM: &str = "enum__Torappu_BuildingData_FormulaItemType";
const WORKSHOP_ROOM: &str = "WORKSHOP";
const FIXED_WORKSHOP_AP_COST: &[&str] = &["building", "fixedWorkshopApCostSince"];
const WORKSHOP_DORM_THRESHOLD_FIX: &[&str] = &["building", "workshopDormThresholdFixAt"];
const FIXED_WORKSHOP_CHARGE: &[&str] = &["building", "fixedWorkshopChargeSince"];

/// 未标记的旧 WAL 保留原成本解析与晶体概率作用域。
const WORKSHOP_BONUS_DECODED: &[&str] = &["building", "workshopBonusDecodedSince"];

pub fn workshop_bonus_decode_enabled(state: &mut PlayerState) -> bool {
    crate::building_skills::skill_data_fixes_enabled(state)
        || crate::ext::ext_get_i64(state, WORKSHOP_BONUS_DECODED).is_some()
}

pub fn enable_workshop_bonus_decode(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, WORKSHOP_BONUS_DECODED, now)?;
    Ok(())
}

pub fn fixed_workshop_ap_cost_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, FIXED_WORKSHOP_AP_COST).is_some()
}

/// 由分片在版本化 WAL 操作内启用；规则入口不自行迁移旧状态。
pub fn enable_fixed_workshop_ap_cost(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !fixed_workshop_ap_cost_enabled(state) {
        crate::ext::ext_set_i64(state, FIXED_WORKSHOP_AP_COST, now)?;
    }
    Ok(())
}

pub fn fixed_workshop_charge_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, FIXED_WORKSHOP_CHARGE).is_some()
}

pub fn enable_fixed_workshop_charge(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !fixed_workshop_charge_enabled(state) {
        crate::ext::ext_set_i64(state, FIXED_WORKSHOP_CHARGE, now)?;
    }
    Ok(())
}


/// 未标记的旧 WAL 保留严格小于阈值的历史比较。
pub fn workshop_dorm_threshold_fix_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, WORKSHOP_DORM_THRESHOLD_FIX).is_some()
}

/// 由分片在版本化 WAL 操作内启用；规则入口不自行迁移旧状态。
pub fn enable_workshop_dorm_threshold_fix(
    state: &mut PlayerState,
    now: i64,
) -> Result<(), RuleError> {
    if !workshop_dorm_threshold_fix_enabled(state) {
        crate::ext::ext_set_i64(state, WORKSHOP_DORM_THRESHOLD_FIX, now)?;
    }
    Ok(())
}

/// 2.7.91 内容包：晶体元件、晶体电路、晶体电子单元；不是原始心情档位条件。
pub(crate) fn crystal_workshop_skill(buff_id: &str) -> bool {
    matches!(
        buff_id,
        "workshop_formula_cost5[000]" | "workshop_formula_device[070]"
    )
}

pub(crate) fn iron_group_workshop_skill(buff_id: &str) -> bool {
    matches!(
        buff_id,
        "workshop_formula_cost5[100]" | "workshop_formula_device[021]"
    )
}

fn workshop_skill_matches_formula(
    buff: &ActiveBuff,
    formula: &WorkshopFormula,
    fixed: bool,
    exact_iron_scope: bool,
) -> bool {
    // The synthesis WAL gates item scope independently of the building clock.
    (!fixed
        || (buff.targets.is_empty()
            || buff
                .targets
                .iter()
                .any(|target| to_buff_type(target) == formula.buff_type))
            && (!crystal_workshop_skill(&buff.buff_id)
                || matches!(formula.item_id.as_str(), "31033" | "31034" | "30145")))
        && (!exact_iron_scope
            || !iron_group_workshop_skill(&buff.buff_id)
            || formula.item_id == "30043")
}

/// 配方的一条材料成本（ItemBundle）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaCost {
    pub id: String,
    /// ItemType 序号；GOLD 是 4。
    pub ty: i64,
    pub count: i64,
}

/// 配方解锁的房间/关卡要求（实现见 [`crate::formula_unlock`]；这里保留旧名别名）。
pub use crate::formula_unlock::{RoomRequirement as UnlockRoom, StageRequirement as UnlockStage};

/// 副产物池的一项（`WorkshopExtraWeightItem`：Weight 缺省 1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraOutcomeItem {
    pub item_id: String,
    pub item_count: i64,
    /// 权重；内容包省略默认值时为 1。
    pub weight: i64,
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
    /// Excel FormulaType 枚举名（F_EVOLVE / F_ASC / ...；勋章 BuildingWorkshopSynthesisGroupByID 用）。
    pub formula_type: String,
    pub costs: Vec<FormulaCost>,
    pub require_rooms: Vec<UnlockRoom>,
    pub require_stages: Vec<UnlockStage>,
    /// 副产物基础概率（0.1 = 10%，真实存档无技能时 = 该值 × 1）。
    pub extra_outcome_rate: f64,
    /// 副产物池（空 = 该配方没有副产物）。
    pub extra_outcome_group: Vec<ExtraOutcomeItem>,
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
        if let Some(formula) = parse_formula(&record, package) {
            out.insert(formula.formula_id.clone(), formula);
        } else if let Ok(key) = std::str::from_utf8(key) {
            tracing::warn!(formula_id = key, "skip malformed workshop formula");
        }
    }
    out
}

fn parse_formula(record: &Record<'_>, package: &Package) -> Option<WorkshopFormula> {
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
    let require_rooms = crate::formula_unlock::parse_room_requirements(record);
    let require_stages = crate::formula_unlock::parse_stage_requirements(record);
    let mut extra_outcome_group = Vec::new();
    if let Some(list) = record.list("ExtraOutcomeGroup") {
        for i in 0..list.len() {
            let Some(item) = list.table(i) else {
                continue;
            };
            let Some(item_id) = item.str("ItemId") else {
                continue;
            };
            extra_outcome_group.push(ExtraOutcomeItem {
                item_id: item_id.to_string(),
                item_count: item.i64("ItemCount").unwrap_or(1).max(1),
                weight: item.i64("Weight").unwrap_or(1).max(1),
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
        formula_type: record
            .i64("FormulaType")
            .and_then(|value| package.enum_name(FORMULA_TYPE_ENUM, value))
            .unwrap_or("")
            .to_string(),
        costs,
        require_rooms,
        require_stages,
        extra_outcome_rate: record.f32("ExtraOutcomeRate").unwrap_or(0.0).max(0.0) as f64,
        extra_outcome_group,
    })
}

/// 配方解锁：房间类型曾达等级 / 房间数 + 关卡通关星数（`unlocks.ts#isFormulaUnlocked`）。
pub fn formula_unlocked(state: &mut PlayerState, formula: &WorkshopFormula) -> bool {
    crate::formula_unlock::requirements_satisfied(
        state,
        &formula.require_rooms,
        &formula.require_stages,
    )
}

/// 1 点心情 = 360000 raw AP（`manpowerDisplayFactor`）。
const AP_PER_POINT: i64 = MOOD_AP_PER_POINT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CostRuleKind {
    /// 心情消耗恒定为 N 点。
    Absolute,
    /// N 点档（或 N 点以上）±X 点。
    Delta,
    /// N 点档（或 N 点以上）÷D。
    Divide,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CostRule {
    pub(crate) kind: CostRuleKind,
    /// 触发档位（点）；Absolute 忽略。
    pub(crate) need: f64,
    /// 是否为「N 以上」阈值档。
    pub(crate) threshold: bool,
    /// Delta 的带符号增量 / Divide 的除数 / Absolute 的目标点数。
    pub(crate) amount: f64,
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
pub(crate) fn parse_cost_rule(description: &str, buff_id: &str, fixed: bool) -> Option<CostRule> {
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
    let need = match tag_number_after(description, "心情消耗为") {
        Some(need) => need,
        None if fixed
            && matches!(
                buff_id,
                "workshop_formula_cost[010]" | "workshop_formula_cost5[000]"
            ) =>
        {
            let anchor = if description.contains("全部心情消耗") {
                "全部心情消耗"
            } else {
                "相应配方全部"
            };
            return Some(CostRule {
                kind: CostRuleKind::Delta,
                need: 0.0,
                threshold: true,
                amount: tag_number_after(description, anchor)?,
                group,
            });
        }
        None => return None,
    };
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

/// 「宿舍内每有<@cc.kw>10</>名心情<@cc.vup>12</>以下的干员时」→ `(12 点门槛, 10 名步长)`。
fn dorm_cost_condition(description: &str) -> Option<(i64, i64)> {
    let at = description.find("宿舍内每有")?;
    let rest = &description[at..];
    let step = first_tag_number(rest)? as i64;
    let mood_at = rest.find("名心情")? + "名心情".len();
    let threshold = first_tag_number(&rest[mood_at..])? as i64;
    Some((threshold, step))
}

/// 适用当前配方的成本修正规则（配方类型过滤 + 同组取更高档）。
fn collect_cost_rules(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
    fixed: bool,
    exact_iron_scope: bool,
) -> Vec<CostRule> {
    let mut by_group: HashMap<String, CostRule> = HashMap::new();
    for buff in buffs {
        if !workshop_skill_matches_formula(buff, formula, fixed, exact_iron_scope) {
            continue;
        }
        if !buff.targets.is_empty()
            && !buff
                .targets
                .iter()
                .any(|target| to_buff_type(target) == formula.buff_type)
        {
            continue;
        }
        // 「宿舍内每有 N 名心情 X 以下的干员时」：只有达到门槛才让这条成本规则生效。
        if buff.description.contains("宿舍内每有") {
            let Some((threshold, step)) = dorm_cost_condition(&buff.description) else {
                continue;
            };
            if ctx.dorm_low_mood(threshold) < step {
                continue;
            }
        }
        let Some(rule) = parse_cost_rule(&buff.description, &buff.buff_id, fixed) else {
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
    let mut rules: Vec<_> = by_group.into_values().collect();
    if fixed {
        rules.sort_by(|left, right| left.group.cmp(&right.group));
    }
    rules
}

/// 每次合成的有效心情消耗（raw AP，>= 0）。
pub fn effective_ap_cost(buffs: &[ActiveBuff], formula: &WorkshopFormula) -> i64 {
    effective_ap_cost_with(buffs, formula, &WorkshopProbContext::default())
}

/// 同 [`effective_ap_cost`]，但带上概率上下文（宿舍心情 / 资源点），用于「宿舍内每有 N 名」门槛。
pub fn effective_ap_cost_with(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
) -> i64 {
    effective_ap_cost_with_fix(buffs, formula, ctx, true, true)
}

fn effective_ap_cost_with_fix(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
    fixed: bool,
    exact_iron_scope: bool,
) -> i64 {
    let base = formula.ap_cost.max(0);
    let rules = collect_cost_rules(buffs, formula, ctx, fixed, exact_iron_scope);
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
    /// 实际入库的主产物数量，不是合成次数。
    pub gained: i64,
    /// 实际入库的副产物，按计划首中顺序合并同 ID。
    pub bonus: Vec<(String, i64)>,
    /// 本次结算返还的心情（raw AP）。
    pub ap_restore: i64,
    /// 每次合成的心情消耗（raw AP）。
    pub ap_cost_per: i64,
    /// 每次合成的龙门币手续费。
    pub gold_cost_per: i64,
}

/// `building_data` 根记录类名（`WorkshopBonus` 等顶层容器从这里读）。
const BUILDING_ROOT_CLASS: &str = "clz_Torappu_BuildingData";
/// 加工站蓄力表（charId → `ws_bonus{tier}_{threshold}` 列表）。
const WORKSHOP_BONUS_FIELD: &str = "WorkshopBonus";
/// 技能表容器名。
const BUFFS_FIELD: &str = "Buffs";

/// 读入 `WorkshopBonus`：干员 charId → ws_bonus id 列表（真实内容包只有 `char_4019_ncdeer`）。
pub fn load_workshop_bonus(package: &Package) -> HashMap<String, Vec<String>> {
    read_workshop_bonus(package, true)
}

#[doc(hidden)]
pub fn load_workshop_bonus_legacy(package: &Package) -> HashMap<String, Vec<String>> {
    read_workshop_bonus(package, false)
}

fn read_workshop_bonus(package: &Package, decode_list: bool) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    let Some(root) = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS) else {
        return out;
    };
    let Some(list) = root.list(WORKSHOP_BONUS_FIELD) else {
        return out;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        let Some(char_id) = entry.str("Key") else {
            continue;
        };
        let mut ids = Vec::new();
        if let Some(values) = if decode_list { entry.string_list("Value") } else { entry.list("Value") } {
            for j in 0..values.len() {
                if let Some(id) = values.str(j) {
                    ids.push(id.to_string());
                }
            }
        }
        if !ids.is_empty() {
            out.insert(char_id.to_string(), ids);
        }
    }
    out
}

/// 物品基础信息（`item_table.Items` 的 `Name` / `Rarity`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemInfo {
    pub name: String,
    /// 稀有度（`workshop_formula_drop` 的 T{档} 与之比对）。
    pub rarity: i64,
}

/// 物品目录：itemId → (名称, 稀有度) + 名称 → itemId。
///
/// `workshop_formula_drop` 类技能在描述里按中文物品名给出产物（例如「必定为 聚酸酯组」），
/// 判定档位则要 `item_table.Items.Rarity`，所以两个方向都建索引。
#[derive(Debug, Clone, Default)]
pub struct ItemCatalog {
    by_id: HashMap<String, ItemInfo>,
    by_name: HashMap<String, String>,
}

impl ItemCatalog {
    /// 物品稀有度；未知物品返回 None。
    pub fn rarity(&self, item_id: &str) -> Option<i64> {
        self.by_id.get(item_id).map(|info| info.rarity)
    }

    /// 物品中文名 → itemId；同名时取索引中先出现的一条。
    pub fn id_by_name(&self, name: &str) -> Option<&str> {
        self.by_name.get(name).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

/// 读入 `item_table.Items` 建物品目录；内容包缺失/损坏时返回空目录（替换规则随之失效）。
pub fn load_item_catalog(package: &Package) -> ItemCatalog {
    let mut catalog = ItemCatalog::default();
    let Some(table) = package.table("item_table") else {
        return catalog;
    };
    let (Some(container), Some(index), Some(fbo)) = (
        table.containers.get("Items"),
        table.indexes.get("Items"),
        table.fbo.as_ref(),
    ) else {
        return catalog;
    };
    let Some(class_name) = container.class.as_deref() else {
        return catalog;
    };
    let Some(class) = package.schema.class(class_name) else {
        return catalog;
    };
    for (key, offset) in index.iter() {
        let Ok(item_id) = std::str::from_utf8(key) else {
            continue;
        };
        let Some(record) = Record::new(fbo, offset as usize, class, &package.schema) else {
            continue;
        };
        let Some(name) = record.str("Name") else {
            continue;
        };
        let rarity = record.i64("Rarity").unwrap_or(0);
        catalog.by_id.insert(
            item_id.to_string(),
            ItemInfo {
                name: name.to_string(),
                rarity,
            },
        );
        catalog
            .by_name
            .entry(name.to_string())
            .or_insert_with(|| item_id.to_string());
    }
    catalog
}

/// 干员中文名 ↔ charId 索引（`character_table.Characters`）。
///
/// 技能描述里的具名条件（如 `workshop_proc_probability&ext`「如果白铁进驻在宿舍」）只给名字，
/// 要换回 charId 才能和 `troop.chars[].charId` 比对。同名（异格共用译名）时取索引中先出现的一条。
#[derive(Debug, Clone, Default)]
pub struct CharNameIndex {
    by_name: HashMap<String, String>,
    by_id: HashMap<String, String>,
}

impl CharNameIndex {
    /// 中文名 → charId；未知名字返回 None。
    pub fn id_by_name(&self, name: &str) -> Option<&str> {
        self.by_name.get(name).map(String::as_str)
    }

    /// charId → 中文名；未知 charId 返回 None。
    pub fn name_of(&self, char_id: &str) -> Option<&str> {
        self.by_id.get(char_id).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

/// 读入 `character_table.Characters` 建名称索引；内容包缺失时返回空索引（具名条件随之不生效）。
pub fn load_char_names(package: &Package) -> CharNameIndex {
    let mut catalog = CharNameIndex::default();
    let Some(char_ids) = package.keys("character_table", "Characters") else {
        return catalog;
    };
    for char_id in char_ids {
        let Some(record) = package.record("character_table", "Characters", &char_id) else {
            continue;
        };
        let Some(name) = record.str("Name") else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        catalog
            .by_name
            .entry(name.to_string())
            .or_insert_with(|| char_id.clone());
        catalog.by_id.insert(char_id, name.to_string());
    }
    catalog
}

/// `workshop_formula_drop` 规则：「产出 T{档} 品质的副产品时，副产品必定为 {物品名}」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForcedDrop {
    /// 触发档位（1/2/3，对齐 `item_table.Items.Rarity`）。
    pub tier: i64,
    /// 必定产出的物品中文名（调用方查 `ItemCatalog` 换 itemId）。
    pub item_name: String,
}

/// 取某个富文本标签（形如 `<@cc.kw>…</>`）里的文本；标签缺失返回 None。
fn tag_text_after<'a>(text: &'a str, anchor: &str) -> Option<&'a str> {
    let rest = &text[text.find(anchor)? + anchor.len()..];
    let end = rest.find("</>")?;
    Some(rest[..end].trim())
}

/// 解析加工站「指定副产物」技能：命中的替换规则；没有则 None。
///
/// 真实描述举例：进驻加工站加工 精英材料 产出 T3 品质的副产品时，副产品必定为 聚酸酯组。
/// `targets`（F_*）需与配方类型匹配（空 targets 视为任意）。
pub fn forced_drop_from_buffs(buffs: &[ActiveBuff], formula_type: &str) -> Option<ForcedDrop> {
    for buff in buffs {
        let desc = buff.description.as_str();
        if !desc.contains("品质的副产品时") || !desc.contains("必定为") {
            continue;
        }
        if !targets_match(buff, formula_type) {
            continue;
        }
        let Some(tier_tag) = tag_text_after(desc, "产出<@cc.kw>") else {
            continue;
        };
        let Some(tier) = tier_tag
            .strip_prefix('T')
            .and_then(|digits| digits.parse::<i64>().ok())
        else {
            continue;
        };
        let Some(item_name) = tag_text_after(desc, "必定为<@cc.kw>") else {
            continue;
        };
        if item_name.is_empty() {
            continue;
        }
        return Some(ForcedDrop {
            tier,
            item_name: item_name.to_string(),
        });
    }
    None
}
/// 合成随机源（实时与重放必须给出相同的值序列）。
pub trait WorkshopRng {
    fn next_f64(&mut self) -> f64;
}

/// splitmix64 种子随机源：同一种子 → 同一序列，跨平台一致。
#[derive(Debug, Clone)]
pub struct SeededRng {
    state: u64,
}

impl SeededRng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed ^ 0x9E37_79B9_7F4A_7C15,
        }
    }
}

impl WorkshopRng for SeededRng {
    fn next_f64(&mut self) -> f64 {
        crate::random::next_f64(&mut self.state)
    }
}

/// 合成随机种子：`(uid, 记录 seq, ts, formulaId, times)` 的 FNV-1a 64。
///
/// WAL 里只记 `{formulaId, times}`；重放时同一个 `seq`/`ts`/`uid` 会得到同一个种子，
/// 前置状态也由同样的历史记录重放得到 ⇒ 随机结果逐字一致。
pub fn synthesis_seed(uid: &str, seq: u64, ts: i64, formula_id: &str, times: i64) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    fnv1a_add(&mut hash, uid.as_bytes());
    fnv1a_add(&mut hash, &seq.to_le_bytes());
    fnv1a_add(&mut hash, &ts.to_le_bytes());
    fnv1a_add(&mut hash, formula_id.as_bytes());
    fnv1a_add(&mut hash, &times.to_le_bytes());
    hash
}

/// F_* 配方类型（由 BuffType 的 W_ 前缀推导，真实数据一一对应）。
fn formula_type(formula: &WorkshopFormula) -> String {
    match formula.buff_type.strip_prefix("W_") {
        Some(rest) => format!("F_{rest}"),
        None => formula.buff_type.clone(),
    }
}

fn targets_match(buff: &ActiveBuff, formula_type: &str) -> bool {
    buff.targets.is_empty()
        || buff
            .targets
            .iter()
            .any(|target| target.eq_ignore_ascii_case(formula_type))
}

/// `ws_bonus1_40` → 40（缺失/畸形回退 16，与参考实现一致）。
pub fn ws_bonus_threshold(bonus_id: &str) -> i64 {
    bonus_id
        .rsplit(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(16)
}

/// ws_bonus 是否适用于该配方类型（比对 `workshop_formula_bonus{tier}[000]` 的 Targets）。
fn ws_bonus_matches(package: &Package, bonus_id: &str, formula_type: &str) -> bool {
    let Some(rest) = bonus_id.strip_prefix("ws_bonus") else {
        return true;
    };
    let tier = rest
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap_or_default();
    if tier.is_empty() {
        return true;
    }
    let buff_id = format!("workshop_formula_bonus{tier}[000]");
    let Some(record) = package.record(BUILDING_TABLE, BUFFS_FIELD, &buff_id) else {
        return true;
    };
    let Some(targets) = record.list("Targets") else {
        return true;
    };
    if targets.len() == 0 {
        return true;
    }
    (0..targets.len())
        .filter_map(|i| targets.str(i))
        .any(|target| target.eq_ignore_ascii_case(formula_type))
}

fn ws_bonus_matches_active_skill(
    buffs: &[ActiveBuff],
    bonus_id: &str,
    formula: &WorkshopFormula,
) -> bool {
    let (skill, eligible_cost) = match bonus_id {
        "ws_bonus1_40" => (
            "workshop_formula_bonus1",
            (1..=4 * AP_PER_POINT).contains(&formula.ap_cost),
        ),
        "ws_bonus2_80" => ("workshop_formula_bonus2", formula.ap_cost == 8 * AP_PER_POINT),
        _ => return false,
    };
    let kind = formula_type(formula);
    eligible_cost
        && buffs
            .iter()
            .any(|buff| buff_group_key(&buff.buff_id) == skill && targets_match(buff, &kind))
}

/// 文本里第一个 `<@cc.…>` 标签内的数值（标签文本到下一个 `<` 为止）。
fn first_tag_number(text: &str) -> Option<f64> {
    let after_tag = &text[text.find("<@cc.")?..];
    let close = after_tag.find(">")?;
    let inner = &after_tag[close + 1..];
    let end = inner.find("<")?;
    inner[..end].trim().parse::<f64>().ok()
}

/// 锚点之后第一个 `<@cc.…>` 标签里的数值。
fn first_tag_number_after(text: &str, anchor: &str) -> Option<f64> {
    let start = text.find(anchor)? + anchor.len();
    first_tag_number(&text[start..])
}

/// 文本里第一个 `<$cc.bd_x>` 资源点标签的标记（如 `bd_ash`）。
fn resource_tag_after(text: &str) -> Option<&str> {
    let start = text.find("<$cc.")? + "<$cc.".len();
    let rest = &text[start..];
    let end = rest.find(">")?;
    Some(&rest[..end])
}

/// 锚点之后第一个带 `%` 的标签数值（百分数已换算成小数）。
fn percent_after(text: &str, anchor: &str) -> Option<f64> {
    let start = text.find(anchor)? + anchor.len();
    parse_percent_values(&text[start..]).first().copied()
}

/// 最后一个 `<@cc.kw>…</>` 标签里的文本（技能描述里的具名干员/职业）。
fn keyword_name(text: &str) -> Option<&str> {
    let at = text.rfind("<@cc.kw>")?;
    let rest = &text[at + "<@cc.kw>".len()..];
    let end = rest.find("</>")?;
    Some(rest[..end].trim())
}

/// `workshop_formula_dorm` 的阈值点数：描述「宿舍内每有 1 名心情 N 以下」，缺省 4 点。
fn dorm_mood_threshold(desc: &str) -> i64 {
    let Some((_, rest)) = desc.split_once("宿舍内每有") else {
        return 4;
    };
    let Some((_, rest)) = rest.split_once("心情") else {
        return 4;
    };
    first_tag_number(rest)
        .map(|value| value.round() as i64)
        .filter(|value| *value > 0)
        .unwrap_or(4)
}

/// 一次合成的概率上下文：宿舍成员心情 / 宿舍成员名字 / 全基建资源点池。
///
/// 资源点池由在岗干员的技能产出汇总（含转化，见 `resource_points` 模块）；
/// 找不到内容包时回退为官方存档形态 `building.rooms.<type>.<slot>.buff.point` 的存量求和。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkshopProbContext {
    pub dorm_aps: Vec<f64>,
    pub dorm_names: HashSet<String>,
    pub resource_points: HashMap<String, i64>,
    pub dorm_mood_threshold_inclusive: bool,
}

impl WorkshopProbContext {
    /// 按启用版本统计宿舍内低于或不高于阈值的人数（1 点 = 360000 AP）。
    pub fn dorm_low_mood(&self, threshold_points: i64) -> i64 {
        let threshold = threshold_points.saturating_mul(MOOD_AP_PER_POINT) as f64;
        self.dorm_aps
            .iter()
            .filter(|ap| {
                if self.dorm_mood_threshold_inclusive {
                    **ap <= threshold
                } else {
                    **ap < threshold
                }
            })
            .count() as i64
    }

    /// 资源点存量；缺失按 0。
    pub fn point(&self, id: &str) -> i64 {
        self.resource_points.get(id).copied().unwrap_or(0)
    }
}

/// 从当前状态收集概率条件所需的上下文。
pub fn workshop_prob_context(
    state: &mut PlayerState,
    names: &CharNameIndex,
    package: Option<&Package>,
) -> Result<WorkshopProbContext, RuleError> {
    let mut ctx = WorkshopProbContext {
        dorm_mood_threshold_inclusive: workshop_dorm_threshold_fix_enabled(state),
        ..WorkshopProbContext::default()
    };
    if let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) {
        for slot_id in slot_ids {
            let room_id = state.get_str(&["building", "roomSlots", &slot_id, "roomId"]);
            if room_id.as_deref() != Some(crate::room::DORMITORY_ROOM) {
                continue;
            }
            let Some(members) = state.get(&["building", "roomSlots", &slot_id, "charInstIds"])
            else {
                continue;
            };
            let Some(list) = members.as_array() else {
                continue;
            };
            for inst in list.iter().filter_map(|value| value.as_i64()) {
                if inst <= 0 {
                    continue;
                }
                let key = inst.to_string();
                let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
                ctx.dorm_aps.push(ap);
                if let Some(char_id) = state.get_str(&["troop", "chars", &key, "charId"]) {
                    if let Some(name) = names.name_of(&char_id) {
                        ctx.dorm_names.insert(name.to_string());
                    }
                }
            }
        }
    }
    // 资源点：优先用技能产出汇总（生产端 + 转化）；没有内容包时回退到官方存档存量。
    if let Some(package) = package {
        ctx.resource_points = crate::resource_points::resource_pool_from_state(state, package)?;
    } else if let Some(room_types) = state.object_keys(&["building", "rooms"]) {
        for room_type in room_types {
            let Some(slot_ids) = state.object_keys(&["building", "rooms", &room_type]) else {
                continue;
            };
            for slot_id in slot_ids {
                let path = [
                    "building",
                    "rooms",
                    room_type.as_str(),
                    slot_id.as_str(),
                    "buff",
                    "point",
                ];
                let Some(points) = state.get(&path) else {
                    continue;
                };
                let Some(map) = points.as_object() else {
                    continue;
                };
                for (id, value) in map {
                    let Some(amount) = value.as_i64() else {
                        continue;
                    };
                    *ctx.resource_points.entry(id.clone()).or_insert(0) += amount;
                }
            }
        }
    }
    Ok(ctx)
}

/// 描述里依赖资源点 / 具名干员的概率加成（百分点换算成小数）。
///
/// 覆盖真实形态（`workshop_formula_frost`、`workshop_proc_probability&ext`）：
/// 每 N 点资源 +Y%、资源达到 N 瓶 +Y%、具名干员进驻宿舍 +Y%。
fn conditional_prob_extras(desc: &str, ctx: &WorkshopProbContext) -> f64 {
    let mut extra = 0.0;
    for segment in desc.split("；").flat_map(|part| part.split(";")) {
        if segment.contains("宿舍内每有") {
            continue;
        }
        if segment.contains('每') {
            // 通用消费句式（含纯数字步长/每拥有/富文本包裹）优先走共享解析。
            if let Some(percent_points) =
                crate::resource_points::resource_point_scaled_percent(segment, &ctx.resource_points)
            {
                extra += percent_points / 100.0;
            } else if let Some((_, rest)) = segment.split_once('每') {
                if let (Some(step), Some(point)) =
                    (first_tag_number(rest), resource_tag_after(rest))
                {
                    if step > 0.0 {
                        if let Some(percent) = percent_after(rest, "额外提升") {
                            let points = ctx.point(point).max(0) as f64;
                            extra += (points / step).floor() * percent;
                        }
                    }
                }
            }
        }
        if let Some((_, rest)) = segment.split_once("达到") {
            if let (Some(need), Some(point)) = (first_tag_number(rest), resource_tag_after(segment))
            {
                if ctx.point(point) >= need as i64 {
                    if let Some(percent) = percent_after(rest, "额外提升") {
                        extra += percent;
                    }
                }
            }
        }
    }
    if let Some(split) = desc.find("进驻在宿舍") {
        let prefix = &desc[..split];
        if let Some(name) = keyword_name(prefix) {
            if ctx.dorm_names.contains(name) {
                if let Some(percent) = percent_after(&desc[split..], "额外提升") {
                    extra += percent;
                }
            }
        }
    }
    extra
}

/// 副产物概率的技能倍率（`workshop-prob.ts#extraOutcomeMultiplier` 的确定性子集）。
///
/// 只看含「副产品的产出概率」的描述：`<@cc.vup>+70%</>` → ×1.7；同组去 `[xxx]` 后缀取最高，
/// 再跨组连乘（中性 1）。`宿舍内每有` 按描述给出的心情阈值（缺省 4 点）统计宿舍低心情人数；
/// 其余技能在基础百分比上叠加资源点/具名干员条件项（`conditional_prob_extras`）。
pub fn extra_outcome_multiplier(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
) -> f64 {
    extra_outcome_multiplier_with_fix(buffs, formula, ctx, true, true)
}

fn extra_outcome_multiplier_with_fix(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
    fixed: bool,
    exact_iron_scope: bool,
) -> f64 {
    let formula_type = formula_type(formula);
    let mut best: HashMap<String, f64> = HashMap::new();
    for buff in buffs {
        if !workshop_skill_matches_formula(buff, formula, fixed, exact_iron_scope) {
            continue;
        }
        let Some(anchor) = buff.description.find("副产品的产出概率") else {
            continue;
        };
        if !targets_match(buff, &formula_type) {
            continue;
        }
        let desc = buff.description.as_str();
        if desc.contains("原始心情消耗为") {
            let Some(need) = first_tag_number_after(desc, "原始心情消耗为") else {
                continue;
            };
            if (need * AP_PER_POINT as f64).round() as i64 != formula.ap_cost {
                continue;
            }
        }
        let clause = &desc[anchor..];
        let clause = match clause.find(|c: char| "，,；;。".contains(c)) {
            Some(end) => &clause[..end],
            None => clause,
        };
        let Some(percent) = parse_percent_values(clause).first().copied() else {
            continue;
        };
        let factor = if desc.contains("宿舍内每有") {
            let low = ctx.dorm_low_mood(dorm_mood_threshold(desc));
            if low <= 0 {
                continue;
            }
            1.0 + percent * low as f64
        } else {
            1.0 + percent + conditional_prob_extras(desc, ctx)
        };
        if factor <= 1.0 {
            continue;
        }
        let key = buff_group_key(&buff.buff_id).to_string();
        let entry = best.entry(key).or_insert(0.0);
        if factor > *entry {
            *entry = factor;
        }
    }
    best.values().fold(1.0, |acc, value| acc * value)
}

/// `workshop_formula_recovery`：每 N 次没有副产物 → 恢复自身一次心情（返回 N）。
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

/// 一次合成的完整计划：随机判定与系数都先算好，执行阶段只做确定性的状态写入。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SynthesisPlan {
    pub formula_id: String,
    pub item_id: String,
    /// 配方族（Excel FormulaType 枚举名，如 F_EVOLVE）。
    pub formula_type: String,
    /// 每次合成的产物数量。
    pub item_count: i64,
    /// 实际合成次数。
    pub applied: i64,
    /// 每次合成的心情消耗（raw AP）。
    pub ap_cost_per: i64,
    /// 每次合成的龙门币手续费。
    pub gold_cost_per: i64,
    /// 材料成本合计：(ItemType, itemId, 数量)。
    pub costs: Vec<(i64, String, i64)>,
    /// 副产物合计：(itemId, 数量)。
    pub bonus: Vec<(String, i64)>,
    /// 心情恢复（`workshop_formula_recovery` 触发的总量，raw AP）。
    pub ap_restore: i64,
    /// 进驻加工站的干员实例（无则 None）。
    pub workshop_char: Option<i64>,
    /// 加工站房间槽位（写 `statistic.noAddition` 用）。
    pub workshop_slot: Option<String>,
    /// 合成后的 `status.workshop.bonusActive`。
    pub bonus_active: i64,
    /// 合成后的蓄力计数：(bonusId, cur, total)。
    pub bonus_state: Vec<(String, i64, i64)>,
    /// 是否需要写回蓄力状态（没有 ws_bonus 技能时不动存档）。
    pub update_bonus: bool,
    /// 合成后的 `rooms.WORKSHOP[slot].statistic.noAddition`（有恢复技能时）。
    pub no_addition: Option<i64>,
}

/// 加工站合成计划：校验/钳制成本、逐次判定副产物与 ws_bonus 蓄力、结算心情恢复计数。
///
/// 随机源由调用方给出（实时与 WAL 重放用同一个 `SeededRng` 种子）；计划本身不改状态，
/// 调用方先写 WAL 再 `apply_workshop_synthesis`。
pub fn plan_workshop_synthesis(
    state: &mut PlayerState,
    formulas: &HashMap<String, WorkshopFormula>,
    bonus_map: &HashMap<String, Vec<String>>,
    items: &ItemCatalog,
    names: &CharNameIndex,
    package: &Package,
    formula_id: &str,
    times: i64,
    rng: &mut impl WorkshopRng,
    version: i64,
) -> Result<Option<SynthesisPlan>, RuleError> {
    if times <= 0 {
        return Ok(None);
    }
    let Some(formula) = formulas.get(formula_id) else {
        return Ok(None);
    };
    let exact_iron_scope = version >= 3;
    let accurate_charge = version >= 4;
    if !formula_unlocked(state, formula) {
        return Ok(None);
    }
    // 加工站干员：(inst, charId, level, evolvePhase, ap)；槽位用于写 statistic。
    let mut workshop_char = None;
    let mut workshop_slot: Option<String> = None;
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
            let Some(inst) = list
                .iter()
                .filter_map(|value| value.as_i64())
                .find(|id| *id > 0)
            else {
                continue;
            };
            let inst_key = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", &inst_key, "charId"]) else {
                continue;
            };
            let level = state
                .get_i64(&["troop", "chars", &inst_key, "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", &inst_key, "evolvePhase"])
                .unwrap_or(0);
            let ap = read_building_ap(state, &inst_key).unwrap_or(0.0);
            workshop_char = Some((inst, char_id, level, phase, ap));
            workshop_slot = Some(slot_id);
            break;
        }
    }
    let can_bonus = matches!(&workshop_char, Some((_, _, _, _, ap)) if *ap > 0.0);
    let buffs = match (&workshop_char, can_bonus) {
        (Some((_, char_id, level, phase, _)), true) => active_buffs_with_slot_selection(
            package,
            char_id,
            *level,
            *phase,
            WORKSHOP_ROOM,
            false,
            crate::accrue::building_clock(state).is_some(),
        ),
        _ => Vec::new(),
    };
    // 概率上下文（宿舍心情/资源点）同时服务于成本侧「宿舍内每有 N 名」门槛，所以提前算一次。
    let prob_ctx = if can_bonus {
        workshop_prob_context(state, names, Some(package))?
    } else {
        WorkshopProbContext::default()
    };
    let fixed_ap_cost = fixed_workshop_ap_cost_enabled(state);
    let (ap_cost_per, gold_cost_per) = if can_bonus {
        (
            effective_ap_cost_with_fix(
                &buffs,
                formula,
                &prob_ctx,
                fixed_ap_cost,
                exact_iron_scope,
            ),
            effective_gold_cost(&buffs, formula),
        )
    } else {
        (formula.ap_cost.max(0), formula.gold_cost.max(0))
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
            // 单次消耗是整数 raw AP；仅计算可合成次数时舍去不足 1 raw AP 的部分。
            affordable = affordable.min(ap.max(0.0) as i64 / ap_cost_per);
        }
    }
    if affordable <= 0 {
        return Ok(None);
    }
    let ftype = formula_type(formula);
    // ws_bonus 蓄力：只有进驻干员持有技能且配方类型匹配时参与。
    let charge_skill_active = accurate_charge
        && can_bonus
        && buffs.iter().any(|buff| {
            matches!(
                buff_group_key(&buff.buff_id),
                "workshop_formula_bonus1" | "workshop_formula_bonus2"
            )
        });
    let bonus_ids = match (&workshop_char, can_bonus) {
        (Some((_, char_id, _, _, _)), true) => bonus_map
            .get(char_id)
            .map(|ids| {
                ids.iter()
                    .filter(|id| {
                        if accurate_charge {
                            !formula.extra_outcome_group.is_empty()
                                && ws_bonus_matches_active_skill(&buffs, id, formula)
                        } else {
                            ws_bonus_matches(package, id, &ftype)
                        }
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut bonus_active = if accurate_charge && charge_skill_active {
        1
    } else {
        state
            .get_i64(&["building", "status", "workshop", "bonusActive"])
            .unwrap_or(0)
    };
    let mut bonus_entries: HashMap<String, (i64, i64)> = HashMap::new();
    if let Some(keys) = state.object_keys(&["building", "status", "workshop", "bonus"]) {
        for key in keys {
            let Some(value) = state.get(&["building", "status", "workshop", "bonus", &key]) else {
                continue;
            };
            let Some(items) = value.as_array() else {
                continue;
            };
            let cur = items.first().and_then(|v| v.as_i64()).unwrap_or(0);
            let total = items.get(1).and_then(|v| v.as_i64()).unwrap_or(1);
            bonus_entries.insert(key, (cur, total));
        }
    }
    // 副产物概率 = 配方基础概率 × 技能倍率（上限 1）。
    let multiplier = if can_bonus {
        extra_outcome_multiplier_with_fix(
            &buffs,
            formula,
            &prob_ctx,
            fixed_ap_cost,
            exact_iron_scope,
        )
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
        let charged = !accurate_charge && bonus_active == 1;
        let natural = accurate_charge
            && can_bonus
            && !formula.extra_outcome_group.is_empty()
            && outcome_rate > 0.0
            && rng.next_f64() < outcome_rate;
        let mut guaranteed = false;
        for bonus_id in &bonus_ids {
            let total = bonus_entries
                .get(bonus_id)
                .map(|(_, total)| (*total).max(1))
                .unwrap_or_else(|| ws_bonus_threshold(bonus_id).max(1));
            let cur = bonus_entries
                .get(bonus_id)
                .map(|(cur, _)| *cur)
                .unwrap_or(0);
            if !touched.iter().any(|id| id == bonus_id) {
                touched.push(bonus_id.clone());
            }
            if accurate_charge {
                let total = ws_bonus_threshold(bonus_id);
                if !natural {
                    let next = cur.clamp(0, total).saturating_add(ap_cost_per / AP_PER_POINT);
                    guaranteed |= next >= total;
                    bonus_entries.insert(bonus_id.clone(), (next % total, total));
                } else if !bonus_entries.contains_key(bonus_id) {
                    bonus_entries.insert(bonus_id.clone(), (0, total));
                }
                continue;
            }
            if charged {
                if !guaranteed {
                    guaranteed = true;
                    bonus_entries.insert(bonus_id.clone(), (0, total));
                } else {
                    let next = if cur + 1 >= total { total } else { cur + 1 };
                    bonus_entries.insert(bonus_id.clone(), (next, total));
                }
                bonus_active = 0;
            } else {
                let next = cur + 1;
                if next >= total {
                    bonus_entries.insert(bonus_id.clone(), (total, total));
                    bonus_active = 1;
                } else {
                    bonus_entries.insert(bonus_id.clone(), (next, total));
                }
            }
        }
        let mut gained = false;
        if !formula.extra_outcome_group.is_empty() {
            let roll = if accurate_charge {
                natural
            } else {
                !charged && outcome_rate > 0.0 && rng.next_f64() < outcome_rate
            };
            if can_bonus && (guaranteed || roll) {
                let total_weight: i64 = formula
                    .extra_outcome_group
                    .iter()
                    .map(|item| item.weight.max(1))
                    .sum();
                let mut pick = rng.next_f64() * total_weight as f64;
                for item in &formula.extra_outcome_group {
                    pick -= item.weight.max(1) as f64;
                    if pick <= 0.0 {
                        let item_id = forced_drop_item(&item.item_id, forced_drop.as_ref(), items);
                        push_item(&mut bonus, &item_id, item.item_count.max(1));
                        gained = true;
                        break;
                    }
                }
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
    // 心情恢复：每 pace 次没有副产物恢复一次配方心情（计数落在 statistic.noAddition）。
    let mut no_addition = None;
    let mut ap_restore = 0i64;
    if let (Some(pace), Some(slot_id)) = (recovery_pace, workshop_slot.as_deref()) {
        let before = state
            .get_i64(&[
                "building",
                "rooms",
                WORKSHOP_ROOM,
                slot_id,
                "statistic",
                "noAddition",
            ])
            .unwrap_or(0);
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

/// 「必定为 X」替换：被抽中副产物的稀有度命中档位时换成 X；名称查不到则保留原产物。
pub fn forced_drop_item(item_id: &str, forced: Option<&ForcedDrop>, items: &ItemCatalog) -> String {
    let Some(forced) = forced else {
        return item_id.to_string();
    };
    if items.rarity(item_id) != Some(forced.tier) {
        return item_id.to_string();
    }
    match items.id_by_name(&forced.item_name) {
        Some(forced_id) => forced_id.to_string(),
        None => item_id.to_string(),
    }
}

fn push_item(items: &mut Vec<(String, i64)>, item_id: &str, count: i64) {
    if let Some(entry) = items.iter_mut().find(|(id, _)| id == item_id) {
        entry.1 += count;
        return;
    }
    items.push((item_id.to_string(), count));
}

/// 执行计划：扣成本/手续费/心情、加主产物与副产物、写蓄力计数与恢复计数。
pub fn apply_workshop_synthesis(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    plan: &SynthesisPlan,
) -> Result<SynthesisOutcome, RuleError> {
    let gold_before = state.get_i64(&["status", "gold"]).unwrap_or(0);
    for (ty, id, total) in &plan.costs {
        if *total <= 0 {
            continue;
        }
        if *ty == ITEM_TYPE_GOLD {
            let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
            state.wallet_set(dtnext_state::WalletCurrency::Gold, (gold - total).max(0))?;
        } else {
            state.inventory_add(id, -total)?;
        }
    }
    if plan.gold_cost_per > 0 {
        let fee = plan.gold_cost_per * plan.applied;
        let gold = state.get_i64(&["status", "gold"]).unwrap_or(0);
        state.wallet_set(dtnext_state::WalletCurrency::Gold, (gold - fee).max(0))?;
    }
    let gold_after = state.get_i64(&["status", "gold"]).unwrap_or(0);
    crate::mission::mission_only::record_gold(
        state,
        package,
        now,
        gold_before.saturating_sub(gold_after),
    )?;
    if let Some(inst) = plan.workshop_char {
        let cost = plan.ap_cost_per * plan.applied;
        let key = inst.to_string();
        let path = ["building", "chars", &key, "ap"];
        if building_ap_fix_enabled(state) {
            if cost > 0 {
                let ap = state.get_f64(&path).unwrap_or(0.0);
                state.set_f64(&path, (ap - cost as f64).max(0.0))?;
            }
            if plan.ap_restore > 0 {
                let ap = state.get_f64(&path).unwrap_or(0.0);
                state.set_f64(&path, (ap + plan.ap_restore as f64).min(MAX_AP as f64))?;
            }
        } else {
            // 旧 WAL 必须按整数读取和写回，包括浮点值读不到时回退为 0。
            if cost > 0 {
                let ap = state.get_i64(&path).unwrap_or(0);
                state.set_i64(&path, (ap - cost).max(0))?;
            }
            if plan.ap_restore > 0 {
                let ap = state.get_i64(&path).unwrap_or(0);
                state.set_i64(&path, (ap + plan.ap_restore).min(MAX_AP))?;
            }
        }
    }
    let gained = plan.item_count * plan.applied;
    if gained > 0 {
        state.inventory_add(&plan.item_id, gained)?;
    }
    for (item_id, count) in &plan.bonus {
        if *count > 0 {
            state.inventory_add(item_id, *count)?;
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
    // 勋章 BuildingWorkshopSynthesisGroupByID：同族不同配方数（实时/重放共用，批量/拆单不重复）。
    if plan.applied > 0 {
        crate::medal_progress::record_workshop_group(state, &plan.formula_type, &plan.formula_id);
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

/// 加工站合成：`/building/workshopSynthesis` 的确定性主体（装载蓄力表、固定种子）。
///
/// 分片层需要把随机种子绑到 WAL 记录上，因此走 `plan_workshop_synthesis` + `apply_workshop_synthesis`；
/// 这个包装用固定种子 0，只适合测试与单次调用。
pub fn workshop_synthesis(
    state: &mut PlayerState,
    formulas: &HashMap<String, WorkshopFormula>,
    package: &Package,
    now: i64,
    formula_id: &str,
    times: i64,
) -> Result<SynthesisOutcome, RuleError> {
    let bonus_map = load_workshop_bonus(package);
    let items = load_item_catalog(package);
    let names = load_char_names(package);
    let mut rng = SeededRng::new(0);
    match plan_workshop_synthesis(
        state, formulas, &bonus_map, &items, &names, package, formula_id, times, &mut rng, 5,
    )? {
        Some(plan) => {
            let item_id = plan.item_id.clone();
            let outcome = apply_workshop_synthesis(state, package, now, &plan)?;
            enable_fixed_workshop_charge(state, 1)?;
            enable_workshop_bonus_decode(state, now)?;
            crate::workshop::apply_workshop_projection(state, package)?;
            if outcome.gained > 0 {
                // 任务事件：加工站合成（WorkshopSynthesis 分支 0，按产物数量累计）。
                crate::mission::on_workshop_synthesis(state, package, &item_id, outcome.gained)?;
            }
            // 任务事件：加工站产出副产物（WorkshopExBonus，每次触发副产物 +1）。
            if !plan.bonus.is_empty() {
                crate::mission::on_workshop_ex_bonus(state, package)?;
            }
            Ok(outcome)
        }
        None => Ok(SynthesisOutcome::default()),
    }
}
