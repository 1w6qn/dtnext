//! 心情档位（changeScale）引擎：房间基础消耗/宿舍恢复 + 干员基建技能心情修正。
//!
//! 语义来源：DoctorateTs \`app/game/modules/building/logic/chars.ts#_recomputeCharScales\`
//! （Apache 校准）。单位约定：1 点/小时 = 100 raw AP/秒，changeScale 即 raw AP/秒；
//! 心情上限 24 点 = 8,640,000。
//!
//! 与参考实现的差异（以官方存档实测为准，见 docs/perf）：
//! - 工作房基础消耗取 **-65**（制造/贸易/加工/会客/人力/发电），头数减免
//!   （制造/贸易 2 人 +5、3 人 +10 raw AP/秒）叠加后与官方存档一致
//!   （-65 + 10 = -55）；参考实现的 \`_workBaseScale\` 用 -55 再加减免会得 -45，
//!   与真实存档 -55 不符，故本实现改按实测口径。
//! - 宿舍技能按作用域分发（官方 buffId 前缀）：all 全员 / self 仅自身 / single 单人
//!   （除施放者外心情最低者）/ shared 均分给心情未满成员；技能值为描述里的
//!   `<@cc.vup>` 点数（点/小时）。宿舍内涣散干员的宿舍技能仍生效（与参考实现一致）。
//! - 宿舍房间线格式投影 `rooms.DORMITORY[slotId].buff.apCost`（all / single.target /
//!   single.value）按官方形状写出；`self`/`exclude` 两个作用域未投影（真实存档无技能时为空表）。
//! - 控制中枢「心情每小时恢复」类技能（control_mp_cost 家族）与「其他设施恢复」
//!   （control_mp_expand_double / control_mp_lonely）不进入 changeScale（官方存档中枢成员
//!   的 changeScale 也是 0），而是投影到房间线格式 `rooms.CONTROL[slotId].buff`：
//!   global.apCost（各持有者最大）、apCost.<instId>（各持有者叠加）、其他设施 apCost、
//!   dormitory.recover；派系条件按描述里的 `<$cc.g.sp>`/`<$cc.g.X>`/`<$cc.tag.X>`/
//!   `<$cc.nation.X>` 对照 character_table.Characters 计数。真实存档复现 25/75/10/5。
//!   启用 building_clock 后，实际速率使用基础消耗、有效进驻减耗和技能修正；
//!   中枢全员恢复使用叠加总量，不再重复加上 global 的单份值。
//! - 中枢生产系数（control_prod/tra/meeting/hire/train 前缀）投影到
//!   `rooms.CONTROL[slotId].buff` 的 `manufacture.speed` / `trading.speed` /
//!   `meeting.speedUp` / `training.speed`（小数比例，如 +7% → 0.07；与房间 buff.speed 同口径），
//!   同种效果（buffId 去 `[xxx]` 后缀）取最高后跨技能求和；支持 token（与某派系同驻中枢）、
//!   「每个进驻在<房间>的<派系>干员」、「每个存在 N 名<派系>干员的贸易站」、
//!   「基建内每有 N 名<派系>干员（可带最多 +X% 上限）」等条件计数；资源点步进
//!   （`control_mp_bd&trade`、`control_prod_bd_spd`）与外势/实地二选一按实时资源池求值。
//!   贵金属专用制造系数单独保存，只回灌 `M_GOLD` 配方房间；其余制造/贸易/训练系数回灌
//!   对应房间 `buff.speed`，会客系数由 `clue` 直接读取 `meeting.speedUp`。
//! - 房间生产系数投影（`crate::room_speed`）：`rooms.<room>.<slot>.buff.speed`（POWER 是
//!   `buff.laborSpeed`）= 每个在岗干员 `*_spd` 族技能的百分比（同组取最高）之和 + 房间基础系数
//!   （制造/贸易每名 `BasicSpeedBuff=0.01`，发电/人力/训练每间一次 0.05）再加中枢全局系数。
//!   计数/条件族支持资源点、宿舍等级、赤金产线、设施数量、招募位等；无法求值的族仍整间跳过并保留官方值。
//!   生产结算直接读回灌后的 `buff.speed`，训练叶子 `trainee.speed` 同步刷新。
//! - 房间心情消耗修正投影 `rooms.<type>.<slot>.buff.apCost.self`（制造/贸易/人力/发电/会客/回收）：
//!   值为「点/小时 × 100」的消耗减少量（`心情每小时消耗 +0.25` → `-25`，`-0.25` → `+25`），
//!   同组取最高档后折算；换班迁移时旧房间同名条目写 0（delta 只表达路径改写），涣散后技能失效归零。
//! - 宿舍「患难之交」（`dorm_exchangeAp`）：满心情的进驻者与前一位进驻者互换 `ap`；
//!   进驻顺序由 `room` 维护，旧 WAL 仍按座位顺序处理。
//! - 宿舍 `dorm_recExcludeOther`（自身 +N/时、且无法获得其他来源恢复）：按独占口径只取自身点数，
//!   不再叠加结构基础/氛围/中枢/其他宿舍技能（官方描述语义；参考实现把它当 all 处理会多算）。
//! - 加工站房间 buff 投影（`rooms.WORKSHOP[slotId].buff`）在 `crate::workshop` 里：
//!   副产品概率倍率 / 龙门币减免 / 四类心情消耗修正 / 心情恢复规则，随换班一起刷新；
//!   配方级心情消耗由 `workshop_synth` 在合成时结算，不经本模块的房间 `apCost.self` 投影。
//! - 宿舍条件/计数型技能（本文件 `DormConditionKind`）：`&profession`（基建内每名职业关键词
//!   干员，如「行医」→ 子职业 `wandermedic`）、`&group`（`<$cc.g.X>` 术语 → GroupId 计数，如「岁」）、
//!   `&tired`（心情不高于 N 点（1 点 = 360000 AP）的成员额外加成）、`&unfull`（每名心情未满成员加成）、
//!   `&lv`（当前宿舍每级加成）、`dorm_powToRecAll`（每间发电站加成）；均带「最多生效 N 名」上限，
//!   同组（去 `[xxx]` 后缀）按折算后的总值取最高。计数范围是「基建内全部在岗干员」（不含副手/活动室
//!   使用者的差异未建模）。
//! - 资源点消费型恢复（`dorm_rec_all&bd`）：「每有 5 点无声共鸣…额外 +0.01」，按**全基建**资源池
//!   `floor(池/步长) × Y` 并入该宿舍的房间级加成（同房间取最高），同时进 changeScale 与投影 `all`；
//!   参考实现用房间局部池，本端按全局池实现并记录偏离。
//! - `dorm_hireToRecAll`：固定恢复值 + 每个额外招募位（不含初始位，数量 = 办公室等级）额外恢复；
//!   与办公室等级联动，随换班/建造重算。
//! - 宿舍 `&tag` 按目标的 TeamId 或术语名单求值，启用基建时钟后生效。全员技能的额外量
//!   只进目标的 changeScale；单体技能按已选目标求值，并使用现有 `single` 投影。
//! - 中枢条件技能由显式分支逐项求值（包括联络速度阈值、指定干员入驻、派系恢复、Aegir 及资源点门槛）；
//!   未匹配 `control_coefficient_value` 专用句式的控制生产条件仍回退为 0。
//!   中枢 `hire.spUp{base,up}` 与
//!   `sSpeed`/`roomSpeed` 子字段**不做**：客户端反编译树
//!   全树搜索 spUp/roomSpeed/speedUp 零命中（客户端不消费），无权威口径可对拍。
use std::collections::{BTreeMap, HashMap, HashSet};

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::RuleError;
pub use crate::building_skills::{
    active_buffs, buff_group_key, normalize_room_type, room_flag_of, ActiveBuff,
};
pub(crate) use crate::building_skills::active_buffs_with_slot_selection;
use crate::building_skills::{BUFFS_CONTAINER, BUILDING_TABLE};

/// 心情上限（raw AP）。
pub const MAX_AP: i64 = 8_640_000;
const BUILDING_AP_FIX: &[&str] = &["building", "preciseApReadSince"];
const MANUFACTURE_SELF_COST_ELIMINATION_FIX: &[&str] = &["building", "manufactureSelfCostEliminationFixAt"];

pub fn building_ap_fix_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, BUILDING_AP_FIX).is_some()
}

pub fn enable_building_ap_fix(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, BUILDING_AP_FIX, now)?;
    Ok(())
}
pub fn manufacture_self_cost_elimination_fix_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, MANUFACTURE_SELF_COST_ELIMINATION_FIX).is_some()
}

pub fn enable_manufacture_self_cost_elimination_fix(
    state: &mut PlayerState,
    now: i64,
) -> Result<(), RuleError> {
    if !manufacture_self_cost_elimination_fix_enabled(state) {
        crate::ext::ext_set_i64(state, MANUFACTURE_SELF_COST_ELIMINATION_FIX, now)?;
    }
    Ok(())
}


/// 旧 WAL 保留整数读取语义；时间结算写出的浮点心情在新版继续参与技能计算。
pub(crate) fn read_building_ap(state: &mut PlayerState, key: &str) -> Option<f64> {
    let path = ["building", "chars", key, "ap"];
    if let Some(ap) = state.get_i64(&path) {
        Some(ap as f64)
    } else if building_ap_fix_enabled(state) {
        state.get_f64(&path)
    } else {
        None
    }
}
/// 工作房基础心情消耗（raw AP/秒，见模块文档的实测口径）。
pub const WORK_BASE_SCALE: i64 = -65;
const STANDARD_WORK_COST: i64 = 100;
/// 宿舍基础恢复的结构项（点/小时）：1.5 + 0.1×等级 + 氛围×0.0004。
pub const DORM_BASE_POINTS: f64 = 1.5;
pub const DORM_PER_LEVEL_POINTS: f64 = 0.1;
pub const DORM_PER_COMFORT_POINTS: f64 = 0.0004;

const DORM_SCOPE_FIX: &[&str] = &["building", "dormSkillScopeFixAt"];
const DORM_MEASURE_SCOPE: &[&str] = &["building", "dormMeasureScopeAt"];
const DORM_SELF_COUNT_FIX: &[&str] = &["building", "dormSelfCountFixAt"];

/// 重算结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoodOutcome {
    /// 档位发生变化的干员数。
    pub changed: usize,
    /// 参与计算的干员数（building.chars 中的条目数）。
    pub considered: usize,
}

/// 工作房是否消耗心情（CONTROL/TRAINING/其他不消耗）。
pub fn work_consumes(room_type: &str) -> bool {
    matches!(
        room_type,
        "MANUFACTURE" | "TRADING" | "WORKSHOP" | "MEETING" | "HIRE" | "POWER"
    )
}

/// 头数心情减免（raw AP/秒）：制造/贸易 2 人 +5、3 人及以上 +10。
pub fn headcount_relief(headcount: usize) -> i64 {
    match headcount {
        0 | 1 => 0,
        2 => 5,
        _ => 10,
    }
}

/// 宿舍技能作用域（官方 buffId 前缀约定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DormScope {
    /// 宿舍全员恢复。
    All,
    /// 仅施放者自身恢复。
    SelfOnly,
    /// 宿舍内除施放者外某个心情未满干员恢复。
    Single,
    /// 总量均分给宿舍内心情未满成员。
    Shared,
}

/// 一条宿舍技能效果（点/小时）。
#[derive(Debug, Clone, PartialEq)]
pub struct DormBuffEntry {
    pub group: String,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq)]
enum DormIndividualTarget {
    EveryoneExceptOwner,
    Named(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
struct DormIndividualEntry {
    group: String,
    value: f64,
    target: DormIndividualTarget,
}

/// 按作用域拆分后的宿舍技能列表。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DormBuffSplit {
    pub all: Vec<DormBuffEntry>,
    pub self_only: Vec<DormBuffEntry>,
    pub single: Vec<DormBuffEntry>,
    pub shared: Vec<DormBuffEntry>,
    /// `dorm_recExcludeOther`：只给自己恢复、且不叠加其他来源（独占口径）。
    pub exclude_self: Vec<DormBuffEntry>,
    /// 条件/计数型宿舍技能（「每名 X 干员」「每有 N 名心情未满」「心情低于 N」…）。
    pub conditionals: Vec<DormConditional>,
    /// `dorm_rec_oneself2` 的第二段：按同宿舍其他干员数量追加给持有者自身。
    self_per_other: Vec<DormBuffEntry>,
    individuals: Vec<DormIndividualEntry>,
}

/// 条件宿舍技能的计数来源。
#[derive(Debug, Clone, PartialEq)]
pub enum DormConditionKind {
    /// 基建内每名满足条件的干员提供 `per` 点/时（`keyword` 为职业关键词或 `cc.g.*` 术语），最多 `cap` 名。
    EntityCount {
        keyword: String,
        per: f64,
        cap: Option<i64>,
    },
    /// 每有 1 间指定房间提供 `per` 点/时。
    RoomCount { room: &'static str, per: f64 },
    /// 每个额外招募位提供 `per` 点/时（不含初始位，数量 = 办公室等级）。
    RecruitSlots { per: f64 },
    /// 当前宿舍每级提供 `per` 点/时。
    PerLevel { per: f64 },
    /// 每有 1 名心情未满的宿舍成员提供 `per` 点/时。
    PerUnfull { per: f64 },
    /// 心情不高于 `threshold_points` 点的成员额外 `extra` 点/时（1 点 = 360000 AP）。
    MoodAtMost { threshold_points: i64, extra: f64 },
}

/// 一条条件宿舍技能：`base` 是与成员无关的基础加成，`kind` 给出计数/条件部分。
#[derive(Debug, Clone, PartialEq)]
pub struct DormConditional {
    pub group: String,
    pub base: f64,
    pub kind: DormConditionKind,
}

/// 按 buffId 前缀判定宿舍技能作用域（与参考实现同口径）。
pub fn classify_dorm_scope(buff_id: &str) -> DormScope {
    if buff_id.starts_with("dorm_rec_all&single") {
        DormScope::Shared
    } else if buff_id.starts_with("dorm_rec_single") {
        DormScope::Single
    } else if buff_id.starts_with("dorm_rec_oneself") {
        DormScope::SelfOnly
    } else {
        DormScope::All
    }
}

/// 描述里所有 `<@cc.vup>N</>` 数值（按出现顺序，点/小时）。
pub fn parse_vup_values(description: &str) -> Vec<f64> {
    parse_tagged_values(description, "<@cc.vup>")
}

fn parse_vdown_values(description: &str) -> Vec<f64> {
    parse_tagged_values(description, "<@cc.vdown>")
}

fn parse_tagged_values(description: &str, marker: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut rest = description;
    while let Some(start) = rest.find(marker) {
        let after = &rest[start + marker.len()..];
        let Some(end) = after.find('<') else { break };
        if let Ok(value) = after[..end].trim().parse::<f64>() {
            out.push(value);
        }
        rest = &after[end..];
    }
    out
}

/// 心情点数 → raw AP（1 点 = 360000 AP，上限 24 点）。
pub const MOOD_AP_PER_POINT: i64 = 360_000;

/// 描述里关键词标签 `<@cc.kw>X</>` 的文本（如「行医」）。
fn keyword_text(description: &str) -> Option<&str> {
    let start = description.find("<@cc.kw>")? + "<@cc.kw>".len();
    let rest = &description[start..];
    let end = rest.find("</>")?;
    Some(&rest[..end])
}

/// 描述里阵营/队伍标签 `<$cc.g.X>` 的术语 id（`cc.g.X`）。
fn group_term_id(description: &str) -> Option<String> {
    let start = description.find("<$cc.g.")? + "<$cc.g.".len();
    let rest = &description[start..];
    let end = rest.find('>')?;
    Some(format!("cc.g.{}", &rest[..end]))
}

/// 「最多生效 N 名」的人数上限。
fn entity_cap(description: &str) -> Option<i64> {
    let start = description.find("最多")?;
    let rest = &description[start..];
    let digits = rest.find("<@cc.kw>")? + "<@cc.kw>".len();
    let tail = &rest[digits..];
    let end = tail.find('<').unwrap_or(tail.len());
    tail[..end].trim().parse::<i64>().ok()
}

/// 宿舍「资源点消费型恢复」：`每有 N 点 <$cc.bd_x> …（额外）+Y`（点/小时，不带 `%`）。
///
/// 例：`dorm_rec_all&bd`「该宿舍内所有干员的心情每小时恢复 +0.2，每有 5 点无声共鸣，
/// 该宿舍内所有干员的心情每小时恢复额外 +0.01（同种效果取最高）」→ `floor(池/5) × 0.01`。
/// 本端资源池是**全基建**口径（产出的持有者常不在同一宿舍），参考实现用房间局部池，
/// 这里按全局池计算并记录偏离。
fn dorm_resource_point_rate(
    description: &str,
    pool: &std::collections::HashMap<String, i64>,
) -> Option<f64> {
    if !description.contains("额外") || description.contains('%') {
        return None;
    }
    let tag_start = description.find("<$cc.bd_")?;
    let tag_rest = &description[tag_start + "<$cc.".len()..];
    let tag_end = tag_rest.find('>')?;
    let tag = &tag_rest[..tag_end];
    let points = pool.get(tag).copied().unwrap_or(0);
    if points <= 0 {
        return Some(0.0);
    }
    // 步长取「每…点 <$cc.bd_x>」子句里的数字（描述开头通常还有 +0.2 基础值，不能直接用首个 vup）。
    let per_at = description[..tag_start].rfind('每')?;
    let step = parse_vup_values(&description[per_at..])
        .into_iter()
        .next()?
        .max(1.0);
    let extra_at = description.find("额外")?;
    let extra = parse_vup_values(&description[extra_at..])
        .into_iter()
        .next()?;
    Some((points as f64 / step).floor() * extra)
}
/// 官方描述里的职业关键词 → 子职业 id（数据里只出现中文职业名，映射集中在处）。
pub fn sub_profession_keyword(keyword: &str) -> Option<&'static str> {
    match keyword {
        "行医" => Some("wandermedic"),
        _ => None,
    }
}

/// 条件技能里与宿舍成员无关的那部分加成（点/时）。
#[allow(clippy::too_many_arguments)]
fn resolve_uniform(
    cond: &DormConditional,
    level: i64,
    unfull: f64,
    room_counts: &std::collections::HashMap<&'static str, i64>,
    entity_counts: &mut std::collections::HashMap<String, i64>,
    stationed: &[(i64, String)],
    package: &Package,
    meta_cache: &mut std::collections::HashMap<String, (String, Option<String>)>,
    extra_recruit_slots: i64,
) -> f64 {
    match &cond.kind {
        DormConditionKind::MoodAtMost { .. } => 0.0,
        DormConditionKind::PerLevel { per } => *per * level as f64,
        DormConditionKind::PerUnfull { per } => *per * unfull,
        DormConditionKind::RoomCount { room, per } => {
            *per * room_counts.get(room).copied().unwrap_or(0) as f64
        }
        DormConditionKind::RecruitSlots { per } => *per * extra_recruit_slots.max(0) as f64,
        DormConditionKind::EntityCount { keyword, per, cap } => {
            let count = match entity_counts.get(keyword) {
                Some(count) => *count,
                None => {
                    let count = count_entities(stationed, keyword, package, meta_cache);
                    entity_counts.insert(keyword.clone(), count);
                    count
                }
            };
            let count = match cap {
                Some(cap) => count.min(*cap),
                None => count,
            };
            *per * count as f64
        }
    }
}

/// 基建内在岗干员里命中关键词的人数（职业关键词或 `cc.g.*` 阵营术语）。
fn count_entities(
    stationed: &[(i64, String)],
    keyword: &str,
    package: &Package,
    meta_cache: &mut std::collections::HashMap<String, (String, Option<String>)>,
) -> i64 {
    let mut count = 0;
    for (_, char_id) in stationed {
        let meta = meta_cache.entry(char_id.clone()).or_insert_with(|| {
            match package.record("character_table", "Characters", char_id) {
                Some(rec) => (
                    rec.str("SubProfessionId").unwrap_or_default().to_string(),
                    rec.str("GroupId").map(|group| group.to_ascii_lowercase()),
                ),
                None => (String::new(), None),
            }
        });
        let matched = if let Some(term) = keyword.strip_prefix("cc.g.") {
            meta.1.as_deref() == Some(term.to_ascii_lowercase().as_str())
        } else {
            sub_profession_keyword(keyword) == Some(meta.0.as_str())
        };
        if matched {
            count += 1;
        }
    }
    count
}

/// 拆分一条技能列表为四类作用域。
///
/// - 资源点行（含 `<$cc.bd_…>` 但没有「恢复」语义，如 `dorm_bd_num`）不是恢复技能；
/// - `dorm_rec_single&oneself` 双数值：首个 = 单体目标、次个 = 自身。
pub fn split_dorm_buffs(buffs: &[ActiveBuff]) -> DormBuffSplit {
    split_dorm_buffs_with_scope_fix(buffs, None, false, false)
}

fn split_dorm_buffs_with_scope_fix(
    buffs: &[ActiveBuff],
    scope_package: Option<&Package>,
    dorm_measure_scope: bool,
    dorm_self_count_fix: bool,
) -> DormBuffSplit {
    let mut out = DormBuffSplit::default();
    for buff in buffs {
        let id = buff.buff_id.as_str();
        let desc = buff.description.as_str();
        if desc.contains("<$cc.bd_") && !desc.contains("恢复") {
            continue;
        }
        let group = buff_group_key(id).to_string();
        if scope_package.is_some() && group == "dorm_rec_all&oneself" {
            for clause in desc.split(['，', '；', '。']) {
                if clause.contains("自身心情每小时恢复") {
                    let value = parse_vup_values(clause)
                        .first()
                        .copied()
                        .or_else(|| parse_vdown_values(clause).first().copied());
                    if let Some(value) = value {
                        out.self_only.push(DormBuffEntry {
                            group: group.clone(),
                            value,
                        });
                    }
                } else if clause.contains("除自身以外所有干员") {
                    if let Some(value) = parse_vup_values(clause).first().copied() {
                        out.individuals.push(DormIndividualEntry {
                            group: group.clone(),
                            value,
                            target: DormIndividualTarget::EveryoneExceptOwner,
                        });
                    }
                } else if clause.contains("所有干员") {
                    if let Some(value) = parse_vup_values(clause).first().copied() {
                        out.all.push(DormBuffEntry {
                            group: group.clone(),
                            value,
                        });
                    }
                }
            }
            continue;
        }
        if let Some(package) = scope_package.filter(|_| group == "dorm_rec_toone") {
            if let Some((term, value)) = group_term_id(desc).zip(parse_vup_values(desc).first().copied()) {
                let names = crate::room_speed::term_member_names(package, &term);
                if !names.is_empty() {
                    out.individuals.push(DormIndividualEntry {
                        group,
                        value,
                        target: DormIndividualTarget::Named(names),
                    });
                }
            }
            continue;
        }
        if id.starts_with("dorm_recExcludeOther") {
            let value = parse_vup_values(desc).first().copied().unwrap_or(0.0);
            out.exclude_self.push(DormBuffEntry { group, value });
            continue;
        }
        if id.starts_with("dorm_rec_single&oneself") {
            let values = parse_vup_values(desc);
            out.single.push(DormBuffEntry {
                group: group.clone(),
                value: values.first().copied().unwrap_or(0.0),
            });
            out.self_only.push(DormBuffEntry {
                group,
                value: values.get(1).copied().unwrap_or(0.0),
            });
            continue;
        }
        if dorm_self_count_fix
            && group == "dorm_rec_oneself2"
            && desc.contains("其他干员")
        {
            let values = parse_vup_values(desc);
            out.self_only.push(DormBuffEntry {
                group: group.clone(),
                value: values.first().copied().unwrap_or(0.0),
            });
            if let Some(value) = values.get(1).copied() {
                out.self_per_other.push(DormBuffEntry { group, value });
            }
            continue;
        }
        // 车尔尼的恢复使用普通单体目标锁；「小节」仍由资源点模块产出。
        if dorm_measure_scope && group == "dorm_rec_bd_n1_n3" {
            if let Some(value) = parse_vup_values(desc).first().copied() {
                out.single.push(DormBuffEntry { group, value });
            }
            continue;
        }
        // 条件/计数型宿舍技能：基础值与计数部分拆开，「每名 X 干员」按基建内人数乘算。
        if id.starts_with("dorm_rec_all&tired") && desc.contains("以下") {
            let values = parse_vup_values(desc);
            let (base, threshold, extra) = if desc.contains("所有干员") {
                (
                    values.first().copied().unwrap_or(0.0),
                    values.get(1).copied().unwrap_or(0.0),
                    values.get(2).copied().unwrap_or(0.0),
                )
            } else {
                (
                    0.0,
                    values.first().copied().unwrap_or(0.0),
                    values.get(1).copied().unwrap_or(0.0),
                )
            };
            out.conditionals.push(DormConditional {
                group,
                base,
                kind: DormConditionKind::MoodAtMost {
                    threshold_points: threshold.round() as i64,
                    extra,
                },
            });
            continue;
        }
        if id.starts_with("dorm_rec_all&unfull")
            && desc.contains("名心情未满的干员")
            && desc.contains("每有")
        {
            let values = parse_vup_values(desc);
            out.conditionals.push(DormConditional {
                group,
                base: values.first().copied().unwrap_or(0.0),
                kind: DormConditionKind::PerUnfull {
                    per: values.get(1).copied().unwrap_or(0.0),
                },
            });
            continue;
        }
        if id.starts_with("dorm_rec_all&lv") && desc.contains("每级") {
            let values = parse_vup_values(desc);
            out.conditionals.push(DormConditional {
                group,
                base: values.first().copied().unwrap_or(0.0),
                kind: DormConditionKind::PerLevel {
                    per: values.get(1).copied().unwrap_or(0.0),
                },
            });
            continue;
        }
        if id.starts_with("dorm_powToRecAll") && desc.contains("发电站") {
            let values = parse_vup_values(desc);
            out.conditionals.push(DormConditional {
                group,
                base: values.first().copied().unwrap_or(0.0),
                kind: DormConditionKind::RoomCount {
                    room: "POWER",
                    per: values.get(1).copied().unwrap_or(0.0),
                },
            });
            continue;
        }
        if id.starts_with("dorm_hireToRecAll") && desc.contains("每个招募位") {
            let values = parse_vup_values(desc);
            out.conditionals.push(DormConditional {
                group,
                base: values.first().copied().unwrap_or(0.0),
                kind: DormConditionKind::RecruitSlots {
                    per: values.get(1).copied().unwrap_or(0.0),
                },
            });
            continue;
        }
        if id.starts_with("dorm_rec_all&profession") && desc.contains("每名") {
            let values = parse_vup_values(desc);
            let keyword = keyword_text(desc).unwrap_or_default().to_string();
            out.conditionals.push(DormConditional {
                group,
                base: 0.0,
                kind: DormConditionKind::EntityCount {
                    keyword,
                    per: values.first().copied().unwrap_or(0.0),
                    cap: entity_cap(desc),
                },
            });
            continue;
        }
        if id.starts_with("dorm_rec_all&group") && desc.contains("每名") {
            let values = parse_vup_values(desc);
            let Some(keyword) = group_term_id(desc) else {
                out.all.push(DormBuffEntry {
                    group,
                    value: values.first().copied().unwrap_or(0.0),
                });
                continue;
            };
            out.conditionals.push(DormConditional {
                group,
                base: 0.0,
                kind: DormConditionKind::EntityCount {
                    keyword,
                    per: values.first().copied().unwrap_or(0.0),
                    cap: entity_cap(desc),
                },
            });
            continue;
        }
        let value = parse_vup_values(desc).first().copied().unwrap_or(0.0);
        let entry = DormBuffEntry { group, value };
        match classify_dorm_scope(id) {
            DormScope::All => out.all.push(entry),
            DormScope::SelfOnly => out.self_only.push(entry),
            DormScope::Single => out.single.push(entry),
            DormScope::Shared => out.shared.push(entry),
        }
    }
    out
}

/// 同组取最高后求和（官方「同种效果取最高」；分组基线为该组首个值，保留负值语义）。
pub fn sum_by_group_max(entries: &[DormBuffEntry]) -> f64 {
    let mut best: HashMap<&str, f64> = HashMap::new();
    for entry in entries {
        let prev = best.get(entry.group.as_str()).copied();
        let value = match prev {
            None => entry.value,
            Some(prev) => prev.max(entry.value),
        };
        best.insert(entry.group.as_str(), value);
    }
    best.values().sum()
}

const DORM_ALL_TEAM_GROUP: &str = "dorm_rec_all&tag";
const DORM_SINGLE_TEAM_GROUP: &str = "dorm_rec_single&tag";

struct DormTeamRate {
    group: &'static str,
    laios: bool,
    named_members: Vec<String>,
    boosted: f64,
}

impl DormTeamRate {
    fn parse(group: &'static str, description: &str, package: &Package) -> Option<Self> {
        let values = parse_vup_values(description);
        let boosted = *values.first()? + *values.get(1)?;
        let mut laios = false;
        let mut named_members = Vec::new();
        for term in description
            .split("<$")
            .skip(1)
            .filter_map(|tail| tail.split_once('>').map(|(term, _)| term))
        {
            match term {
                "cc.tag.dungeon" => laios = true,
                // 狩猎小队跨 TeamId，不能把行动组或预备组全员算进去。
                "cc.tag.mh" | "cc.tag.mh2" | "cc.g.sm" | "cc.g.laterano" | "cc.gvial" => {
                    named_members.extend(crate::room_speed::term_member_names(package, term));
                }
                _ => {}
            }
        }
        if named_members.is_empty() && group == "dorm_rec_single_P" {
            if let Some(name) = description
                .split_once("如果目标是")
                .and_then(|(_, clause)| keyword_text(clause))
                .filter(|name| !name.contains('<'))
            {
                named_members.push(name.to_owned());
            }
        }
        (laios || !named_members.is_empty()).then_some(Self {
            group,
            laios,
            named_members,
            boosted,
        })
    }

    fn matches(&self, character: dtnext_data::Record<'_>) -> bool {
        (self.laios
            && character
                .str("TeamId")
                .is_some_and(|team| team.eq_ignore_ascii_case("laios")))
            || character
                .str("Name")
                .is_some_and(|name| self.named_members.iter().any(|member| member == name))
    }
}

const DORM_LOCK_ENABLED: &[&str] = &["building", "dormSingleLockAt"];

pub fn dorm_lock_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, DORM_LOCK_ENABLED).is_some()
}

pub fn dorm_skill_scope_fix_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, DORM_SCOPE_FIX).is_some()
}

pub fn enable_dorm_skill_scope_fix(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, DORM_SCOPE_FIX, now)?;
    Ok(())
}

pub fn dorm_measure_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, DORM_MEASURE_SCOPE).is_some()
}

pub fn enable_dorm_measure_scope(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, DORM_MEASURE_SCOPE, now)?;
    Ok(())
}

pub fn dorm_self_count_fix_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, DORM_SELF_COUNT_FIX).is_some()
}

pub fn enable_dorm_self_count_fix(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, DORM_SELF_COUNT_FIX, now)?;
    Ok(())
}

pub fn enable_dorm_lock(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !dorm_lock_enabled(state) {
        crate::ext::ext_set_i64(state, DORM_LOCK_ENABLED, now)?;
    }
    Ok(())
}

fn lock_dorm_single_target(
    state: &mut PlayerState,
    slot: &str,
    owners: &[i64],
    eligible: impl Fn(i64) -> bool,
    fallback: Option<i64>,
) -> Result<Option<i64>, RuleError> {
    let path = ["building", "dormSingleLock", slot];
    let seats = state
        .get(&["building", "roomSlots", slot, "charInstIds"])
        .unwrap_or_default();
    let seat = |inst| {
        seats
            .as_array()?
            .iter()
            .position(|value| value.as_i64() == Some(inst))
    };
    let owners: Vec<_> = owners
        .iter()
        .filter_map(|&inst| Some((inst, seat(inst)?)))
        .collect();
    let prior = crate::ext::ext_get(state, &path);
    let kept = prior.as_ref().and_then(|lock| {
        let target = lock["target"].as_i64()?;
        let target_seat = seat(target)?;
        let same_owner = lock["owners"].as_array()?.iter().any(|entry| {
            owners.iter().any(|&(inst, pos)| {
                entry[0].as_i64() == Some(inst) && entry[1].as_u64() == Some(pos as u64)
            })
        });
        (same_owner && eligible(target) && lock["seat"].as_u64() == Some(target_seat as u64))
            .then_some(target)
    });
    let chosen = kept.or(fallback).filter(|_| !owners.is_empty());
    if let Some((target, pos)) = chosen.and_then(|target| Some((target, seat(target)?))) {
        // 新增持有者不改变已有锁；只在旧持有者都离开或目标不再有效时重选。
        let next = serde_json::json!({"target": target, "seat": pos, "owners": owners});
        if prior.as_ref() != Some(&next) {
            crate::ext::ext_set(state, &path, next)?;
        }
    } else {
        crate::ext::ext_remove(state, &path)?;
    }
    Ok(chosen)
}

/// 从描述里解析「心情每小时消耗」的修正量（点/小时，正数 = 消耗增加）。
///
/// 真实数据形态：\`…心情每小时消耗<@cc.vdown>+0.25</>\` → +0.25（消耗增加，档位 -25）；
/// \`…心情每小时消耗<@cc.vup>-0.25</>\` → -0.25（消耗减少，档位 +25）。
pub fn parse_mood_cost_points(description: &str) -> Option<f64> {
    let anchor = description.find("心情每小时消耗")?;
    let rest = &description[anchor..];
    parse_next_stat_tag(rest).map(|(_kind, value)| value)
}

/// 解析「所有/全体干员心情每小时消耗 -X」类房间级减免（点/小时，正数 = 减免）。
pub fn parse_room_wide_relief_points(description: &str) -> Option<f64> {
    if !description.contains("心情每小时消耗") {
        return None;
    }
    let room_wide = description.contains("所有干员") || description.contains("全体干员");
    if !room_wide {
        return None;
    }
    let anchor = description.find("心情每小时消耗")?;
    let (_kind, value) = parse_next_stat_tag(&description[anchor..])?;
    if value < 0.0 {
        Some(-value)
    } else {
        None
    }
}

/// 解析控制中枢「所有宿舍内所有干员的心情每小时恢复 +X」（点/小时）。
pub fn parse_control_dorm_points(description: &str) -> Option<f64> {
    if !description.contains("宿舍") || !description.contains("干员的心情每小时恢复") {
        return None;
    }
    let anchor = description.find("干员的心情每小时恢复")?;
    let (_kind, value) = parse_next_stat_tag(&description[anchor..])?;
    if value > 0.0 {
        Some(value)
    } else {
        None
    }
}

/// 「消除…心情消耗」类描述 → 该房间基础消耗归零。
pub fn parse_mood_eliminate(description: &str) -> bool {
    description.contains("消除") && description.contains("心情消耗")
}

/// 找锚点之后第一个 \`<@cc.vup>…</>\` / \`<@cc.vdown>…</>\` 数值标签。
fn parse_next_stat_tag(text: &str) -> Option<(&'static str, f64)> {
    let (start, kind) = match (text.find("<@cc.vup>"), text.find("<@cc.vdown>")) {
        (Some(up), Some(down)) => {
            if up < down {
                (up, "vup")
            } else {
                (down, "vdown")
            }
        }
        (Some(up), None) => (up, "vup"),
        (None, Some(down)) => (down, "vdown"),
        (None, None) => return None,
    };
    let tag_len = if kind == "vup" {
        "<@cc.vup>".len()
    } else {
        "<@cc.vdown>".len()
    };
    let after = &text[start + tag_len..];
    let end = after.find('<')?;
    let raw = after[..end].trim();
    raw.parse::<f64>().ok().map(|v| (kind, v))
}

/// 重算所有干员的心情档位（changeScale），返回变更情况。
///
/// 规则（按官方存档实测口径）：
/// - 未进驻 → 0；
/// - 宿舍 → round((1.5 + 0.1×等级 + 氛围×0.0004 + 控制中枢宿舍全局加成) × 100)；
/// - 输出房（制造/贸易/加工/会客/人力/发电）→ -65 + 头数减免（制造/贸易）+ 房间级减免
///   - 自身技能心情修正（同组取最高档）；
/// - 控制中枢基础档位为 0；启用基建时钟后再叠加中枢全员/个人技能修正；训练室按专精心情成本结算；
///   其他未处理房间 → 0。
///
/// `package` 为空时跳过（没有技能数据只算基础项会把技能修正抹平成错误值）。
///
/// 热路径注意：本函数在每次换班类请求后调用，因此只做路径级读取（不克隆
/// building.chars / troop.chars 整棵子树），在岗干员的技能行也只解析一次。
pub fn recompute_char_scales(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<MoodOutcome, RuleError> {
    recompute_char_scales_at(state, package, 0)
}

/// 带业务时钟的重算入口；`now > 0` 时同步刷新训练剩余 ETA。
pub fn recompute_char_scales_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<MoodOutcome, RuleError> {
    recompute_char_scales_inner(state, package, now, true)
}

/// 贸易方案手动设置的库存上限不能被自动房间投影覆盖。
pub fn refresh_trade_solution_mood(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<MoodOutcome, RuleError> {
    recompute_char_scales_inner(state, Some(package), now, false)
}

fn recompute_char_scales_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    project_room_outputs: bool,
) -> Result<MoodOutcome, RuleError> {
    let Some(package) = package else {
        return Ok(MoodOutcome::default());
    };
    crate::specialization::reconcile_training_staffing(state, package)?;
    let Some(slot_keys) = state.object_keys(&["building", "roomSlots"]) else {
        return Ok(MoodOutcome::default());
    };

    struct SlotInfo {
        room_type: String,
        level: i64,
        members: Vec<i64>,
    }
    let mut slots: Vec<(String, SlotInfo)> = Vec::with_capacity(slot_keys.len());
    let mut assigned: HashMap<i64, usize> = HashMap::new();
    for slot_id in slot_keys {
        let room_type = state
            .get_str(&["building", "roomSlots", slot_id.as_str(), "roomId"])
            .unwrap_or_default();
        let level = state
            .get_i64(&["building", "roomSlots", slot_id.as_str(), "level"])
            .unwrap_or(1);
        let members: Vec<i64> = state
            .get(&["building", "roomSlots", slot_id.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_i64())
                    .filter(|id| *id > 0)
                    .collect()
            })
            .unwrap_or_default();
        let index = slots.len();
        for inst in members.iter().copied() {
            assigned.insert(inst, index);
        }
        slots.push((
            slot_id,
            SlotInfo {
                room_type,
                level,
                members,
            },
        ));
    }

    // 在岗干员事实 + 其房间类型下激活的技能行（每人一次）。
    let mut facts: HashMap<i64, (i64, i64, bool)> = HashMap::new();
    let mut char_ids: HashMap<i64, String> = HashMap::new();
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    let self_cost_elimination_fix =
        highest_per_slot && manufacture_self_cost_elimination_fix_enabled(state);
    let mut insts: Vec<i64> = assigned.keys().copied().collect();
    insts.sort_unstable();
    for inst in insts {
        let room_type = slots[assigned[&inst]].1.room_type.clone();
        let key = inst.to_string();
        let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
            continue;
        };
        let level = state
            .get_i64(&["troop", "chars", key.as_str(), "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
            .unwrap_or(0);
        let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
        // 宿舍是休息语境：宿舍内涣散干员的宿舍技能仍生效（与参考实现一致）。
        let dispersed = ap <= 0.0 && room_type != "DORMITORY";
        active.insert(
            inst,
            active_buffs_with_slot_selection(
                package,
                &char_id,
                level,
                phase,
                &room_type,
                dispersed,
                highest_per_slot,
            ),
        );
        facts.insert(inst, (level, phase, dispersed));
        char_ids.insert(inst, char_id);
    }

    // 控制中枢 → 宿舍全局加成（同组取最高档）。
    let mut control_best: HashMap<String, f64> = HashMap::new();
    let mut elite_dorm_recovery = 0.0_f64;
    for (inst, buffs) in active.iter() {
        if slots[assigned[inst]].1.room_type != "CONTROL" {
            continue;
        }
        for buff in buffs {
            if highest_per_slot && buff.buff_id.starts_with("control_dorm_rec_tag") {
                if let Some(points) = parse_control_dorm_points(&buff.description) {
                    elite_dorm_recovery = elite_dorm_recovery.max(points);
                }
                continue;
            }
            if let Some(points) = parse_control_dorm_points(&buff.description) {
                let family = buff_group_key(&buff.buff_id);
                let key = if highest_per_slot && family == "control_dorm_rec2" {
                    "control_dorm_rec"
                } else {
                    family
                }
                .to_string();
                let entry = control_best.entry(key).or_insert(f64::MIN);
                if points > *entry {
                    *entry = points;
                }
            }
        }
    }
    let dorm_global: f64 = control_best
        .values()
        .copied()
        .filter(|value| *value > f64::MIN)
        .sum();
    let elite_dorm_names = if elite_dorm_recovery > 0.0 {
        crate::room_speed::term_member_names(package, "cc.g.elite")
    } else {
        Vec::new()
    };

    // 房间级修正：所有/全体干员心情消耗减免、消除心情消耗。
    let mut room_relief = vec![0.0_f64; slots.len()];
    let mut room_eliminate = vec![false; slots.len()];
    let mut room_self_cost_eliminate = vec![false; slots.len()];
    for (index, (_, info)) in slots.iter().enumerate() {
        for inst in info.members.iter().copied() {
            let Some(buffs) = active.get(&inst) else {
                continue;
            };
            for buff in buffs {
                if parse_mood_eliminate(&buff.description)
                    && !(self_cost_elimination_fix
                        && info.room_type == "MANUFACTURE"
                        && buff.buff_id.starts_with("manu_cost_all"))
                {
                    room_eliminate[index] = true;
                }
                if self_cost_elimination_fix
                    && info.room_type == "MANUFACTURE"
                    && buff.buff_id.starts_with("manu_cost_all")
                {
                    room_self_cost_eliminate[index] = true;
                }
                if let Some(points) = parse_room_wide_relief_points(&buff.description) {
                    room_relief[index] = room_relief[index].max(points);
                }
            }
        }
    }

    // 宿舍作用域：# 每个宿舍槽位的房间级/单体/自身/均分修正。
    let activity_room_exclusion =
        crate::building_skills::activity_room_exclusion_enabled(state);
    let stationed: Vec<(i64, String)> = {
        let mut insts: Vec<i64> = if activity_room_exclusion {
            slots
                .iter()
                .filter(|(_, info)| info.room_type != "PRIVATE")
                .flat_map(|(_, info)| info.members.iter().copied())
                .collect()
        } else {
            char_ids.keys().copied().collect()
        };
        insts.sort_unstable();
        insts.dedup();
        insts
            .into_iter()
            .filter_map(|inst| char_ids.get(&inst).map(|id| (inst, id.clone())))
            .collect()
    };
    let mut room_counts: std::collections::HashMap<&'static str, i64> =
        std::collections::HashMap::new();
    for (_, info) in slots.iter() {
        if info.room_type == "POWER" {
            *room_counts.entry("POWER").or_insert(0) += 1;
        } else if info.room_type == "HIRE" {
            *room_counts.entry("HIRE").or_insert(0) += 1;
        }
    }
    let mut entity_counts: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    let mut meta_cache: std::collections::HashMap<String, (String, Option<String>)> =
        std::collections::HashMap::new();
    // 全基建资源池：宿舍「资源点消费型恢复」与后面的房间生产系数/房间投影共用一次汇总。
    let room_slots: Vec<(String, String, i64, Vec<i64>)> = slots
        .iter()
        .map(|(slot_id, info)| {
            (
                slot_id.clone(),
                info.room_type.clone(),
                info.level,
                info.members.clone(),
            )
        })
        .collect();
    let resource_pool = crate::resource_points::resource_pool_from_active(
        state,
        &room_slots,
        &active,
        Some(package),
    )?;
    if highest_per_slot {
        let points = resource_pool.get("bd_b1").copied().unwrap_or(0).max(0) as f64;
        for (index, (_, info)) in slots
            .iter()
            .enumerate()
            .filter(|(_, (_, info))| info.room_type == "TRADING")
        {
            for buff in info
                .members
                .iter()
                .filter_map(|inst| active.get(inst))
                .flatten()
            {
                let desc = &buff.description;
                let mut relief = match buff_group_key(&buff.buff_id) {
                    "trade_cost" => -parse_mood_cost_points(desc).unwrap_or(0.0),
                    "trade_cost&bd2" => {
                        let Some((base, extra)) = desc.split_once("每有") else {
                            continue;
                        };
                        let Some((_, step)) =
                            parse_next_stat_tag(extra).filter(|(_, step)| *step > 0.0)
                        else {
                            continue;
                        };
                        let Some((_, rate)) = extra
                            .split_once("额外")
                            .and_then(|(_, tail)| parse_next_stat_tag(tail))
                        else {
                            continue;
                        };
                        -parse_next_stat_tag(base).map_or(0.0, |(_, value)| value)
                            - (points / step).floor() * rate
                    }
                    _ => continue,
                };
                if !relief.is_finite() {
                    relief = 0.0;
                }
                room_relief[index] = room_relief[index].max(relief);
            }
        }
    }
    let extra_recruit_slots = crate::resource_points::extra_recruit_slots(&room_slots);
    let dorm_lock = crate::ext::ext_get_i64(state, DORM_LOCK_ENABLED).is_some_and(|at| now >= at);
    let dorm_scope_fix = crate::ext::ext_get_i64(state, DORM_SCOPE_FIX).is_some_and(|at| now >= at);
    let dorm_measure_scope = crate::ext::ext_get_i64(state, DORM_MEASURE_SCOPE).is_some_and(|at| now >= at);
    let dorm_self_count_fix = crate::ext::ext_get_i64(state, DORM_SELF_COUNT_FIX).is_some_and(|at| now >= at);

    let mut dorm_info: HashMap<String, DormInfo> = HashMap::new();
    for (slot_id, info) in slots.iter() {
        if info.room_type != "DORMITORY" {
            continue;
        }
        let mut all_entries: Vec<DormBuffEntry> = Vec::new();
        let mut single_entries: Vec<DormBuffEntry> = Vec::new();
        let mut all_team_rates = Vec::new();
        let mut single_team_rates = Vec::new();
        let mut shared_entries: Vec<DormBuffEntry> = Vec::new();
        let mut self_of: HashMap<i64, f64> = HashMap::new();
        let mut exclude_other: HashSet<i64> = HashSet::new();
        let mut conditional_entries: Vec<DormConditional> = Vec::new();
        let mut individual_entries: Vec<(i64, DormIndividualEntry)> = Vec::new();
        let mut single_owners: Vec<i64> = Vec::new();
        let mut aps: Vec<(i64, f64)> = Vec::new();
        for inst in info.members.iter().copied() {
            let key = inst.to_string();
            let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
            aps.push((inst, ap));
            let Some(buffs) = active.get(&inst) else {
                continue;
            };
            let split = split_dorm_buffs_with_scope_fix(
                buffs,
                dorm_scope_fix.then_some(package),
                dorm_measure_scope,
                dorm_self_count_fix,
            );
            if !split.exclude_self.is_empty() {
                // 「自身恢复 N、但不叠加其他来源」：独占口径，忽略该干员的其他宿舍技能加成。
                self_of.insert(inst, sum_by_group_max(&split.exclude_self));
                exclude_other.insert(inst);
                continue;
            }
            all_entries.extend(split.all);
            shared_entries.extend(split.shared);
            conditional_entries.extend(split.conditionals);
            individual_entries.extend(split.individuals.into_iter().map(|entry| (inst, entry)));
            if !split.single.is_empty() {
                single_entries.extend(split.single);
                single_owners.push(inst);
            }
            // 没有基建时钟的旧 WAL 仍只消费描述里的第一个数值。
            if highest_per_slot {
                for buff in buffs {
                    let (rates, group) = match buff_group_key(&buff.buff_id) {
                        DORM_ALL_TEAM_GROUP => (&mut all_team_rates, DORM_ALL_TEAM_GROUP),
                        DORM_SINGLE_TEAM_GROUP => (&mut single_team_rates, DORM_SINGLE_TEAM_GROUP),
                        "dorm_rec_single_P" if dorm_lock => {
                            (&mut single_team_rates, "dorm_rec_single_P")
                        }
                        "dorm_rec_single_power" if dorm_lock => {
                            (&mut single_team_rates, "dorm_rec_single_power")
                        }
                        _ => continue,
                    };
                    if let Some(rate) = DormTeamRate::parse(group, &buff.description, package) {
                        rates.push(rate);
                    }
                }
            }
            let self_sum = sum_by_group_max(&split.self_only)
                + if dorm_self_count_fix {
                    sum_by_group_max(&split.self_per_other)
                        * info.members.len().saturating_sub(1) as f64
                } else {
                    0.0
                };
            if self_sum != 0.0 {
                self_of.insert(inst, self_sum);
            }
        }
        // 同种效果取最高：固定式技能与条件式技能同组时按折算后的总值比较，不叠加。
        let mut best_by_group: HashMap<String, f64> = HashMap::new();
        for entry in all_entries.iter() {
            let slot = best_by_group.entry(entry.group.clone()).or_insert(f64::MIN);
            if entry.value > *slot {
                *slot = entry.value;
            }
        }
        let unfull_count = aps.iter().filter(|(_, ap)| *ap < MAX_AP as f64).count() as f64;
        for cond in conditional_entries.iter() {
            let total = cond.base
                + resolve_uniform(
                    cond,
                    info.level,
                    unfull_count,
                    &room_counts,
                    &mut entity_counts,
                    &stationed,
                    package,
                    &mut meta_cache,
                    extra_recruit_slots,
                );
            let slot = best_by_group.entry(cond.group.clone()).or_insert(f64::MIN);
            if total > *slot {
                *slot = total;
            }
        }
        let all_bonus: f64 = best_by_group
            .values()
            .copied()
            .filter(|value| *value > f64::MIN)
            .sum();
        let mut team_bonus_of = HashMap::new();
        if let Some(&base) = best_by_group
            .get(DORM_ALL_TEAM_GROUP)
            .filter(|_| !all_team_rates.is_empty())
        {
            for inst in &info.members {
                let boosted = char_ids
                    .get(inst)
                    .and_then(|id| package.record("character_table", "Characters", id))
                    .and_then(|char| {
                        all_team_rates
                            .iter()
                            .filter(|rate| rate.matches(char))
                            .map(|rate| rate.boosted)
                            .reduce(f64::max)
                    });
                if let Some(boosted) = boosted.filter(|&boosted| boosted > base) {
                    // 房间已计入同族基础档，只给目标补足到它的最高档。
                    team_bonus_of.insert(*inst, boosted - base);
                }
            }
        }
        // 资源点消费型恢复：同房间取最高后并入房间级加成（进 changeScale，也进投影 all）。
        let mut point_extra = 0.0_f64;
        for inst in info.members.iter().copied() {
            let Some(buffs) = active.get(&inst) else {
                continue;
            };
            for buff in buffs {
                if let Some(rate) = dorm_resource_point_rate(&buff.description, &resource_pool) {
                    point_extra = point_extra.max(rate);
                }
            }
        }
        let all_bonus = all_bonus + point_extra;
        let mut individual_bonus_of = HashMap::new();
        for target in info.members.iter().filter(|_| !individual_entries.is_empty()) {
            let target_name = char_ids
                .get(target)
                .and_then(|id| package.record("character_table", "Characters", id))
                .and_then(|record| record.str("Name"));
            let mut best = std::collections::BTreeMap::<&str, f64>::new();
            for (owner, entry) in &individual_entries {
                let applies = match &entry.target {
                    DormIndividualTarget::EveryoneExceptOwner => owner != target,
                    DormIndividualTarget::Named(names) => target_name
                        .is_some_and(|name| names.iter().any(|candidate| candidate == name)),
                };
                if applies {
                    let value = best.entry(entry.group.as_str()).or_insert(entry.value);
                    *value = value.max(entry.value);
                }
            }
            // 全员档已计入房间基值；同族定向档只补比基值高的部分。
            let bonus = best
                .into_iter()
                .map(|(group, value)| {
                    (value - best_by_group.get(group).copied().unwrap_or_default()).max(0.0)
                })
                .sum::<f64>();
            if bonus != 0.0 {
                individual_bonus_of.insert(*target, bonus);
            }
        }
        let shared_total = sum_by_group_max(&shared_entries);
        let mut single_target = None;
        let mut lowest_ap = f64::INFINITY;
        for (inst, ap) in aps.iter().copied() {
            if single_owners.contains(&inst)
                || ap >= MAX_AP as f64
                || (dorm_lock && exclude_other.contains(&inst))
            {
                continue;
            }
            if ap < lowest_ap {
                lowest_ap = ap;
                single_target = Some(inst);
            }
        }
        if dorm_lock {
            single_target = lock_dorm_single_target(
                state,
                slot_id,
                &single_owners,
                |inst| {
                    !single_owners.contains(&inst)
                        && !exclude_other.contains(&inst)
                        && aps.iter().any(|&(id, ap)| id == inst && ap < MAX_AP as f64)
                },
                single_target,
            )?;
        }
        if let Some(character) = single_target
            .filter(|_| !single_team_rates.is_empty())
            .and_then(|inst| char_ids.get(&inst))
            .and_then(|id| package.record("character_table", "Characters", id))
        {
            single_entries.extend(
                single_team_rates
                    .iter()
                    .filter(|rate| rate.matches(character))
                    .map(|rate| DormBuffEntry {
                        group: rate.group.to_string(),
                        value: rate.boosted,
                    }),
            );
        }
        let single_bonus = if dorm_lock {
            single_target.map_or(0.0, |_| {
                single_entries
                    .iter()
                    .map(|entry| entry.value)
                    .fold(0.0, f64::max)
            })
        } else {
            sum_by_group_max(&single_entries)
        };
        let unfull = unfull_count;
        let shared_per = if unfull > 0.0 {
            shared_total / unfull
        } else {
            0.0
        };
        dorm_info.insert(
            slot_id.clone(),
            DormInfo {
                all_bonus,
                team_bonus_of,
                individual_bonus_of,
                single_bonus,
                single_target,
                shared_per,
                self_of,
                exclude_other,
                conditionals: conditional_entries,
            },
        );
    }

    // 时钟接管后，同一份中枢投影也用于计算实际心情速率。
    let mut occupancy = RoomOccupancy {
        faction_roster: control_faction_roster_enabled(state),
        ..RoomOccupancy::default()
    };
    for (slot_id, info) in slots.iter() {
        let chars = info
            .members
            .iter()
            .filter_map(|inst| char_ids.get(inst).cloned())
            .collect::<Vec<_>>();
        if info.room_type == "TRAINING"
            && training_specialization_active(state, slot_id, &info.members)
        {
            occupancy.training_specialization = true;
        }
        if !chars.is_empty() {
            occupancy.slots.push((info.room_type.clone(), chars));
        }
    }
    let control_members: Vec<(i64, String)> = slots
        .iter()
        .filter(|(_, info)| info.room_type == "CONTROL")
        .flat_map(|(_, info)| info.members.iter())
        .filter_map(|inst| char_ids.get(inst).map(|char_id| (*inst, char_id.clone())))
        .collect();
    let working_count = |members: &[i64]| {
        members
            .iter()
            .filter(|inst| facts.get(inst).is_some_and(|(_, _, dispersed)| !dispersed))
            .count()
    };
    let root = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData");
    let control_relief = root
        .and_then(|root| root.table("ControlData"))
        .and_then(|control| control.i64("BasicCostBuff"))
        .unwrap_or(-5)
        .saturating_neg()
        .saturating_mul(
            control_members
                .iter()
                .filter(|(inst, _)| facts.get(inst).is_some_and(|(_, _, dispersed)| !dispersed))
                .count() as i64,
        );
    let control_room_members: Vec<(String, Vec<i64>)> = slots
        .iter()
        .map(|(_, info)| (info.room_type.clone(), info.members.clone()))
        .collect();
    let has_amiya = control_members.iter().any(|(_, id)| id == "char_002_amiya");
    let control_training_scope = highest_per_slot && control_training_scope_enabled(state);
    let control_static_skill_scope = control_static_skill_scope_enabled(state);
    let has_reset_partner = control_members
        .iter()
        .any(|(_, id)| id == "char_4182_oblvns");
    let local_trade_threshold = control_trade_threshold_enabled(state);
    let mut control_projection = slots
        .iter()
        .find(|(_, info)| info.room_type == "CONTROL")
        .map(|(control_slot, _)| {
            (
                control_slot.as_str(),
                control_projection_from_active(
                    &control_members,
                    &active,
                    package,
                    dorm_global,
                    &occupancy,
                    control_training_scope,
                    activity_room_exclusion,
                    control_static_skill_scope,
                    &resource_pool,
                    highest_per_slot,
                    control_expansion_enabled(state),
                    control_faction_mood_enabled(state),
                    local_trade_threshold,
                ),
            )
        });
    if highest_per_slot || control_static_skill_scope {
        if let Some((_, projection)) = &mut control_projection {
            projection.room_products = control_room_products(
                &room_slots,
                &control_members,
                &active,
                &char_ids,
                package,
                local_trade_threshold,
                control_static_skill_scope && !highest_per_slot,
            );
        }
    }
    if let Some((control_slot, projection)) = &control_projection {
        write_control_projection(state, control_slot, projection)?;
    }

    let Some(char_keys) = state.object_keys(&["building", "chars"]) else {
        return Ok(MoodOutcome::default());
    };
    let control = control_projection.as_ref().map(|(_, projection)| projection);
    let refresh_outputs = |state: &mut PlayerState| -> Result<(), RuleError> {
        if project_room_outputs {
            // 速度技能可能依赖刚重算的订单上限。
            crate::trading::apply_trade_limit_projection(
                state, &room_slots, &active, &char_ids, package, control,
            )?;
            crate::room_speed::write_from_active(
                state, &room_slots, &active, &resource_pool, Some(package), &char_ids, control,
            )?;
        }
        if highest_per_slot {
            crate::trading::prepare_fixed_orders(state, package, now)?;
        }
        Ok(())
    };
    let scoped_trade_mood = crate::trading::long_order_mood_enabled(state);
    if scoped_trade_mood {
        // 先锁定下一单，再据其内容计算下一段心情费率。
        refresh_outputs(state)?;
    }
    let trade_long_costs: Vec<bool> = slots.iter().map(|(slot, info)| {
        allows_long_order_cost(state, slot, &info.room_type, scoped_trade_mood)
    }).collect();
    let hire_idle_mood = crate::accrue::hire_idle_mood_enabled(state);
    let mut changed = 0_usize;
    let mut considered = 0_usize;
    for key in char_keys {
        let Ok(inst) = key.parse::<i64>() else {
            continue;
        };
        considered += 1;
        let scale = match assigned.get(&inst) {
            None => 0,
            Some(index) => {
                let (slot_id, info) = &slots[*index];
                match info.room_type.as_str() {
                    "CONTROL" if highest_per_slot || control_static_skill_scope => {
                        let global = control_projection
                            .as_ref()
                            .and_then(|(_, projection)| {
                                projection
                                    .per_inst_ap_cost
                                    .iter()
                                    .find(|(target, _)| *target == inst)
                            })
                            .map_or(0, |(_, value)| *value);
                        let mut personal = active.get(&inst).map_or(0, |buffs| {
                            let eligible: Vec<ActiveBuff> = buffs
                                .iter()
                                .filter(|buff| {
                                    (!buff.buff_id.starts_with("control_mp_cost&bd3")
                                        || resource_pool.get("bd_mujica").copied().unwrap_or(0)
                                            >= 40)
                                        && !buff.buff_id.starts_with("control_mp_aegir1")
                                        && !buff.buff_id.starts_with("control_mp_bd&trade")
                                        && !buff.buff_id.starts_with("control_clue_cost")
                                        && !buff.buff_id.starts_with("control_mp&meet_spd")
                                        && (!buff.buff_id.starts_with("control_meeting&mp_cost")
                                            || control_members.iter().any(|(other, id)| {
                                                *other != inst
                                                    && occupancy.matches_faction(
                                                        package,
                                                        id,
                                                        FactionKind::Group,
                                                        "sargon",
                                                    )
                                            }))
                                })
                                .cloned()
                                .collect();
                            -points_to_scale(skill_mood_cost(&eligible))
                        });
                        if let Some(buffs) = active.get(&inst) {
                            for buff in buffs
                                .iter()
                                .filter(|buff| buff.buff_id.starts_with("control_mp_bd&trade"))
                            {
                                let desc = &buff.description;
                                if let Some(step) = desc
                                    .split_once("每有")
                                    .and_then(|(_, tail)| parse_vup_values(tail).first().copied())
                                    .filter(|step| *step > 0.0)
                                {
                                    let points =
                                        resource_pool.get("bd_mujica").copied().unwrap_or(0).max(0)
                                            as f64;
                                    personal -= points_to_scale(
                                        (points / step).floor()
                                            * parse_mood_cost_points(desc).unwrap_or(0.0),
                                    );
                                }
                            }
                        }
                        let name = char_ids
                            .get(&inst)
                            .and_then(|id| package.record("character_table", "Characters", id))
                            .and_then(|record| record.str("Name"));
                        for (other, _) in control_members.iter().filter(|(other, _)| *other != inst)
                        {
                            for buff in active.get(other).into_iter().flatten() {
                                let desc = &buff.description;
                                if buff.buff_id.starts_with("control_mp&meet_spd")
                                    && keyword_text(desc).is_some_and(|target| Some(target) == name)
                                {
                                    personal -= points_to_scale(
                                        parse_mood_cost_points(desc).unwrap_or(0.0),
                                    );
                                } else if buff.buff_id.starts_with("control_dorm_rec2") {
                                    if let Some((_, clause)) = desc.split_once("；当与") {
                                        if keyword_text(clause)
                                            .is_some_and(|target| Some(target) == name)
                                        {
                                            personal += points_to_scale(
                                                parse_vup_values(clause)
                                                    .first()
                                                    .copied()
                                                    .unwrap_or(0.0),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(rate) = control_aegir_personal_rate(
                            state,
                            package,
                            &control_room_members,
                            &char_ids,
                            inst,
                            &active,
                        ) {
                            personal += points_to_scale(rate);
                        }
                        let is_sui = char_ids.get(&inst).is_some_and(|id| {
                            char_in_faction(package, id, FactionKind::Group, "sui")
                        });
                        let facility_reset = is_sui
                            && control_members.iter().any(|(holder, _)| {
                                active.get(holder).is_some_and(|buffs| {
                                    buffs.iter().any(|buff| {
                                        buff.buff_id.starts_with("control_facCostReset")
                                    })
                                })
                            });
                        if facility_reset && personal < 0 {
                            personal = 0;
                        }
                        if has_amiya {
                            let double = control_members
                                .iter()
                                .filter_map(|(holder, _)| {
                                    active
                                        .get(holder)
                                        .into_iter()
                                        .flatten()
                                        .filter(|buff| {
                                            buff.buff_id.starts_with("control_mp_cost_double")
                                        })
                                        .filter_map(|buff| {
                                            parse_vup_values(&buff.description).first().copied()
                                        })
                                        .max_by(f64::total_cmp)
                                })
                                .max_by(f64::total_cmp);
                            let is_double_target =
                                char_ids.get(&inst).is_some_and(|id| id == "char_002_amiya");
                            let owns_double = active.get(&inst).is_some_and(|buffs| {
                                buffs
                                    .iter()
                                    .any(|b| b.buff_id.starts_with("control_mp_cost_double"))
                            });
                            if let Some(double) = double.filter(|_| is_double_target || owns_double)
                            {
                                personal += points_to_scale(double);
                            }
                        }
                        if has_reset_partner
                            && active.get(&inst).is_some_and(|buffs| {
                                buffs
                                    .iter()
                                    .any(|buff| buff.buff_id.starts_with("control_mp_cost_reset"))
                            })
                        {
                            personal = personal.max(0);
                        }
                        -STANDARD_WORK_COST + control_relief + global + personal
                            - control_room_mood_penalty(&control_members, &active, inst)
                    }
                    "RECYCLE" if crate::recycle::working(state, package, slot_id, now) => {
                        -STANDARD_WORK_COST + control_relief
                            - active
                                .get(&inst)
                                .map_or(0, |buffs| points_to_scale(skill_mood_cost(buffs)))
                    }
                    "TRAINING" if highest_per_slot => active.get(&inst).map_or(0, |buffs| {
                        let cost = crate::room_speed::training_mood_cost(
                            state,
                            package,
                            slot_id,
                            &info.members,
                            inst,
                            buffs,
                        );
                        if cost == 0.0 {
                            0
                        } else {
                            -points_to_scale(cost) + control_relief
                        }
                    }),
                    "DORMITORY" => {
                        let comfort = state
                            .get_f64(&[
                                "building",
                                "rooms",
                                "DORMITORY",
                                slot_id.as_str(),
                                "comfort",
                            ])
                            .unwrap_or(0.0);
                        let excluded = dorm_info
                            .get(slot_id)
                            .map(|dorm| dorm.exclude_other.contains(&inst))
                            .unwrap_or(false);
                        if excluded {
                            // 「无法获得其他来源提供的心情恢复效果」：只有自身技能点数。
                            let self_points = dorm_info
                                .get(slot_id)
                                .and_then(|dorm| dorm.self_of.get(&inst).copied())
                                .unwrap_or(0.0);
                            points_to_scale(self_points)
                        } else {
                            let mut points = DORM_BASE_POINTS
                                + DORM_PER_LEVEL_POINTS * info.level as f64
                                + DORM_PER_COMFORT_POINTS * comfort
                                + dorm_global;
                            if char_ids
                                .get(&inst)
                                .and_then(|id| package.record("character_table", "Characters", id))
                                .and_then(|record| record.str("Name"))
                                .is_some_and(|name| {
                                    elite_dorm_names.iter().any(|elite| elite == name)
                                })
                            {
                                points += elite_dorm_recovery;
                            }
                            if let Some(dorm) = dorm_info.get(slot_id) {
                                points += dorm.all_bonus;
                                points +=
                                    dorm.individual_bonus_of.get(&inst).copied().unwrap_or(0.0);
                                if let Some(&extra) = dorm.team_bonus_of.get(&inst) {
                                    points += extra;
                                }
                                points += dorm.self_of.get(&inst).copied().unwrap_or(0.0);
                                if dorm.single_target == Some(inst) {
                                    points += dorm.single_bonus;
                                }
                                let key = inst.to_string();
                                let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
                                if ap < MAX_AP as f64 {
                                    points += dorm.shared_per;
                                }
                                for cond in dorm.conditionals.iter() {
                                    if let DormConditionKind::MoodAtMost {
                                        threshold_points,
                                        extra,
                                    } = &cond.kind
                                    {
                                        if ap <= (threshold_points * MOOD_AP_PER_POINT) as f64 {
                                            points += *extra;
                                        }
                                    }
                                }
                            }
                            points_to_scale(points)
                        }
                    }
                    "WORKSHOP" if highest_per_slot => 0,
                    "HIRE" if hire_idle_mood && crate::accrue::hire_stock_full(state, package, slot_id) => 0,
                    room_type if work_consumes(room_type) => {
                        if room_eliminate[*index] {
                            0
                        } else {
                            let mut scale = if highest_per_slot {
                                -STANDARD_WORK_COST + control_relief
                            } else {
                                WORK_BASE_SCALE
                            };
                            if matches!(room_type, "MANUFACTURE" | "TRADING") {
                                let room_relief = if highest_per_slot {
                                    let field = if room_type == "MANUFACTURE" {
                                        "ManufactManpowerCostByNum"
                                    } else {
                                        "TradingManpowerCostByNum"
                                    };
                                    let count = working_count(&info.members);
                                    root.and_then(|root| root.list(field))
                                        .and_then(|list| {
                                            list.i64(count.min(list.len().saturating_sub(1)))
                                        })
                                        .map(i64::saturating_neg)
                                        .unwrap_or_else(|| headcount_relief(count))
                                } else {
                                    headcount_relief(info.members.len())
                                };
                                scale += room_relief;
                            }
                            scale += points_to_scale(room_relief[*index]);
                            if let Some((_, projection)) =
                                control_projection.as_ref().filter(|_| highest_per_slot)
                            {
                                let control_room = match room_type {
                                    "POWER" => "power",
                                    "MANUFACTURE" => "manufacture",
                                    "TRADING" => "trading",
                                    "HIRE" => "hire",
                                    "MEETING" => "meeting",
                                    _ => "",
                                };
                                scale += projection
                                    .room_ap_costs
                                    .iter()
                                    .find(|(name, _)| *name == control_room)
                                    .map(|(_, value)| *value)
                                    .unwrap_or(0);
                            }
                            if let Some(buffs) = active.get(&inst) {
                                if highest_per_slot {
                                    let formula = (room_type == "MANUFACTURE")
                                        .then(|| {
                                            state
                                                .get_str(&[
                                                    "building",
                                                    "rooms",
                                                    room_type,
                                                    slot_id,
                                                    "formulaId",
                                                ])
                                                .and_then(|id| {
                                                    crate::room_speed::formula_buff_type(
                                                        package, &id,
                                                    )
                                                })
                                        })
                                        .flatten();
                                    let room_workers = working_count(&info.members);
                                    scale -= points_to_scale(skill_mood_cost(buffs.iter().filter(
                                        |buff| {
                                            if room_type == "MANUFACTURE"
                                                && room_self_cost_eliminate[*index]
                                            {
                                                return false;
                                            }
                                            let family = buff_group_key(&buff.buff_id);
                                            if room_type == "MANUFACTURE"
                                                && !crate::room_speed::buff_targets_match(
                                                    &buff.targets,
                                                    formula.as_deref(),
                                                )
                                            {
                                                return false;
                                            }
                                            if room_type == "TRADING"
                                                && (matches!(family, "trade_cost" | "trade_cost&bd2")
                                                    || (family == "trade_ord_long" && !trade_long_costs[*index]))
                                            {
                                                return false;
                                            }
                                            if room_type == "MEETING" {
                                                let desc = buff.description.as_str();
                                                if desc.contains("只有自身处于工作状态")
                                                    && room_workers != 1
                                                    || desc
                                                        .contains("与其他干员进驻会客室一起工作时")
                                                        && room_workers < 2
                                                {
                                                    return false;
                                                }
                                                if family == "meet_spd&bd" && desc.contains("当与")
                                                {
                                                    return keyword_text(desc).is_some_and(
                                                        |name| {
                                                            info.members
                                                                .iter()
                                                                .filter(|other| **other != inst)
                                                                .filter(|other| {
                                                                    facts.get(other).is_some_and(
                                                                        |(_, _, dispersed)| {
                                                                            !dispersed
                                                                        },
                                                                    )
                                                                })
                                                                .filter_map(|other| {
                                                                    char_ids.get(other)
                                                                })
                                                                .any(|id| {
                                                                    package
                                                                        .record(
                                                                            "character_table",
                                                                            "Characters",
                                                                            id,
                                                                        )
                                                                        .and_then(|record| {
                                                                            record.str("Name")
                                                                        })
                                                                        == Some(name)
                                                                })
                                                        },
                                                    );
                                                }
                                                if family == "meet_spd&sami"
                                                    && desc.contains("一起工作时")
                                                {
                                                    return info
                                                        .members
                                                        .iter()
                                                        .filter(|other| **other != inst)
                                                        .filter(|other| {
                                                            facts.get(other).is_some_and(
                                                                |(_, _, dispersed)| !dispersed,
                                                            )
                                                        })
                                                        .filter_map(|other| char_ids.get(other))
                                                        .any(|id| {
                                                            matches_described_faction(
                                                                package, id, desc,
                                                            )
                                                        });
                                                }
                                            }
                                            if family == "hire_spd_cost&clue"
                                                && buff.description.contains("每个招募位")
                                            {
                                                return false;
                                            }
                                            if room_type == "TRADING"
                                                && matches!(
                                                    family,
                                                    "trade_ord_spd&cost_P"
                                                        | "trade_ord_limit&cost_P"
                                                )
                                            {
                                                return keyword_text(&buff.description)
                                                    .is_some_and(|partner| {
                                                        info.members
                                                            .iter()
                                                            .filter(|other| **other != inst)
                                                            .filter_map(|other| char_ids.get(other))
                                                            .any(|id| {
                                                                package
                                                                    .record(
                                                                        "character_table",
                                                                        "Characters",
                                                                        id,
                                                                    )
                                                                    .and_then(|record| {
                                                                        record.str("Name")
                                                                    })
                                                                    == Some(partner)
                                                            })
                                                    });
                                            }
                                            true
                                        },
                                    )));
                                    if room_type == "HIRE" {
                                        let office_relief = buffs
                                            .iter()
                                            .filter(|buff| {
                                                buff.buff_id.starts_with("hire_spd_cost&clue")
                                                    && buff.description.contains("每个招募位")
                                            })
                                            .filter_map(|buff| {
                                                parse_mood_cost_points(&buff.description)
                                            })
                                            .min_by(f64::total_cmp)
                                            .unwrap_or(0.0);
                                        scale -= points_to_scale(
                                            office_relief * extra_recruit_slots as f64,
                                        );
                                    }
                                } else {
                                    scale -= points_to_scale(skill_mood_cost(buffs));
                                }
                            }
                            scale
                        }
                    }
                    _ => 0,
                }
            }
        };
        let stored = state
            .get_i64(&["building", "chars", key.as_str(), "changeScale"])
            .unwrap_or_default();
        if stored != scale {
            state
                .set_i64(&["building", "chars", key.as_str(), "changeScale"], scale)
                .map_err(|err| RuleError::internal(err.to_string()))?;
            changed += 1;
        }
    }
    for (slot_id, dorm) in dorm_info.iter() {
        write_dorm_projection(state, slot_id.as_str(), dorm, dorm_global)?;
    }
    // 加工站房间 buff 投影（跟心情档位无关，但同样只依赖进驻干员，随换班一起刷新）。
    crate::workshop::apply_workshop_projection(state, package)?;

    // 房间级心情消耗修正投影（apCost.self，复用上面已解析的激活技能）。
    let recycle_cost_projection = crate::recycle::mood_cost_projection_enabled(state);
    let cost_slots: Vec<(String, String, Vec<i64>)> = slots
        .iter()
        .filter(|(_, info)| {
            is_cost_room(&info.room_type)
                && (info.room_type != "RECYCLE" || recycle_cost_projection)
        })
        .map(|(slot_id, info)| {
            (
                slot_id.clone(),
                info.room_type.clone(),
                info.members.clone(),
            )
        })
        .collect();
    write_room_ap_cost(state, &cost_slots, &active, Some(package))?;

    if !scoped_trade_mood {
        refresh_outputs(state)?;
    }
    if highest_per_slot {
        crate::accrue::project_labor_speed(state)?;
        if now > 0 {
            crate::accrue::refresh_hire_timeline(state, package, now)?;
        }
    }
    crate::recycle::project(state, package, now, &active)?;
    // 训练 speed 是独立叶子，随房间 speed（含中枢训练加成）变化时同步刷新。
    crate::specialization::refresh_training_speeds(state, now)?;

    // 资源点房间投影（官方线格式把技能产出落在持有者所在房间的 buff.point）。
    crate::resource_points::write_from_active(state, &room_slots, &active, Some(package))?;
    crate::clue::tendency::reconcile(state, &room_slots, &active, now)?;

    Ok(MoodOutcome {
        changed,
        considered,
    })
}

fn control_aegir_personal_rate(
    state: &mut PlayerState,
    package: &Package,
    rooms: &[(String, Vec<i64>)],
    char_ids: &HashMap<i64, String>,
    inst: i64,
    active: &HashMap<i64, Vec<ActiveBuff>>,
) -> Option<f64> {
    let buffs = active.get(&inst)?;
    let aegir = buffs
        .iter()
        .find(|buff| buff.buff_id.starts_with("control_mp_aegir1"))?;
    let outside_dorm = rooms
        .iter()
        .filter(|(room, _)| room != "DORMITORY" && room != "PRIVATE")
        .flat_map(|(_, members)| members.iter())
        .filter(|other| {
            char_ids
                .get(other)
                .is_some_and(|id| char_in_faction(package, id, FactionKind::Group, "abyssal"))
        })
        .count();
    let values = parse_vup_values(&aegir.description);
    if outside_dorm > 0 {
        let drain = parse_mood_cost_points(&aegir.description)
            .unwrap_or_else(|| values.first().copied().unwrap_or(0.0));
        Some(-drain * outside_dorm as f64)
    } else {
        let dorm_full = rooms
            .iter()
            .filter(|(room, _)| room == "DORMITORY")
            .flat_map(|(_, members)| members.iter())
            .any(|other| {
                char_ids
                    .get(other)
                    .is_some_and(|id| char_in_faction(package, id, FactionKind::Group, "abyssal"))
                    && read_building_ap(state, &other.to_string()).unwrap_or(MAX_AP as f64)
                        >= MAX_AP as f64
            });
        Some(
            values.first().copied().unwrap_or(0.0)
                + if dorm_full {
                    values.get(1).copied().unwrap_or(0.0)
                } else {
                    0.0
                },
        )
    }
}

fn control_room_mood_penalty(
    members: &[(i64, String)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    target: i64,
) -> i64 {
    let mut rates: HashMap<&str, f64> = HashMap::new();
    for (holder, _) in members {
        let Some(buffs) = active.get(holder) else {
            continue;
        };
        for buff in buffs {
            let id = buff_group_key(&buff.buff_id);
            let global = id == "control_clue_cost";
            let others = id == "control_clue_cost&faction";
            if !global && !others {
                continue;
            }
            if others && *holder == target {
                continue;
            }
            if global && !buff.description.contains("控制中枢内所有干员") {
                continue;
            }
            if let Some(cost) = parse_mood_cost_points(&buff.description) {
                let rate = rates.entry(id).or_insert(f64::MIN);
                *rate = rate.max(cost);
            }
        }
    }
    points_to_scale(
        rates
            .values()
            .copied()
            .filter(|value| *value > f64::MIN)
            .sum(),
    )
}

/// 同组取已解锁最高档的心情消耗（点/小时，正数 = 消耗增加）。
fn skill_mood_cost<'a>(active: impl IntoIterator<Item = &'a ActiveBuff>) -> f64 {
    let mut best: HashMap<&str, (f64, i64, i64)> = HashMap::new();
    for buff in active {
        let Some(points) = parse_mood_cost_points(&buff.description) else {
            continue;
        };
        // 房间级减免由调用方按房间统一应用，不重复计入持有者自身。
        if parse_room_wide_relief_points(&buff.description).is_some() {
            continue;
        }
        let key = buff_group_key(&buff.buff_id);
        let higher = match best.get(key) {
            None => true,
            Some((_, prev_phase, prev_level)) => {
                (buff.cond_phase, buff.cond_level) > (*prev_phase, *prev_level)
            }
        };
        if higher {
            best.insert(key, (points, buff.cond_phase, buff.cond_level));
        }
    }
    best.values().map(|(points, _, _)| *points).sum()
}

/// 点/小时 → raw AP/秒（×100），四舍五入。
pub fn points_to_scale(points: f64) -> i64 {
    (points * 100.0).round() as i64
}

/// 单个宿舍槽位的技能修正（点/小时）。
#[derive(Debug, Clone, Default)]
struct DormInfo {
    all_bonus: f64,
    team_bonus_of: HashMap<i64, f64>,
    individual_bonus_of: HashMap<i64, f64>,
    single_bonus: f64,
    single_target: Option<i64>,
    shared_per: f64,
    self_of: HashMap<i64, f64>,
    /// `dorm_recExcludeOther` 持有者：只吃自身恢复、屏蔽其他来源。
    exclude_other: HashSet<i64>,
    /// 条件/计数型技能（基础与计数已折算进 `all_bonus`；这里只留逐成员条件）。
    conditionals: Vec<DormConditional>,
}

/// 写宿舍线格式投影 `rooms.DORMITORY[slotId].buff.apCost`（官方形状）。
///
/// 参考实现与真实存档一致：`all` = 房间级技能修正 + 控制中枢宿舍全局加成（**不含**结构基础），
/// `single.target` 为单体恢复目标（无则 JSON null），`single.value` 为单体恢复量。
/// `self` / `exclude` 两个作用域本实现不投影（真实存档无技能时均为空表），`point` 保持原值。
fn write_dorm_projection(
    state: &mut PlayerState,
    slot_id: &str,
    dorm: &DormInfo,
    control_global: f64,
) -> Result<(), RuleError> {
    let slot_key = slot_id.to_string();
    let base = [
        "building",
        "rooms",
        "DORMITORY",
        slot_key.as_str(),
        "buff",
        "apCost",
    ];
    let all_path: Vec<&str> = base.iter().copied().chain(["all"]).collect();
    let all_value = points_to_scale(dorm.all_bonus + control_global);
    write_i64_if_changed(state, &all_path, all_value)?;

    let target_path: Vec<&str> = base.iter().copied().chain(["single", "target"]).collect();
    let target = match dorm.single_target {
        Some(inst) => serde_json::Value::String(inst.to_string()),
        None => serde_json::Value::Null,
    };
    let current = state.get(&target_path);
    if current.as_ref() != Some(&target) {
        state
            .set_value(&target_path, target)
            .map_err(|err| RuleError::internal(err.to_string()))?;
    }

    let value_path: Vec<&str> = base.iter().copied().chain(["single", "value"]).collect();
    write_i64_if_changed(state, &value_path, points_to_scale(dorm.single_bonus))?;
    Ok(())
}

fn write_i64_if_changed(
    state: &mut PlayerState,
    path: &[&str],
    value: i64,
) -> Result<(), RuleError> {
    if state.get_i64(path) == Some(value) {
        return Ok(());
    }
    state
        .set_i64(path, value)
        .map(|_| ())
        .map_err(|err| RuleError::internal(err.to_string()))
}

/// 控制中枢线格式投影值（心情类已换算为 ×100 的整数；生产系数为小数比例）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlProjection {
    /// `buff.global.apCost`：中枢内所有干员心情恢复（同种效果取最高）。
    pub global_ap_cost: i64,
    /// `buff.apCost[instId]`：逐干员恢复量（各持有者叠加）。
    pub per_inst_ap_cost: Vec<(i64, i64)>,
    /// `buff.<room>.apCost`：其他/部分设施在岗干员恢复（room2 / room1）。
    pub room_ap_costs: Vec<(&'static str, i64)>,
    /// `buff.dormitory.recover`：宿舍全局恢复。
    pub dorm_recover: i64,
    /// `buff.manufacture.speed`：所有制造站生产力（小数，0.02 = +2%）。
    pub manufacture_speed: f64,
    /// 仅贵金属配方制造站生效的全局生产力（`control_prod_bd_spd`）。
    pub manufacture_gold_speed: f64,
    /// `buff.trading.speed`：所有贸易站订单效率。
    pub trading_speed: f64,
    /// 人力办公室联络速度。
    pub hire_speed: f64,
    /// 只比较办公室固有联络速度的全局阈值技能。
    pub(crate) hire_threshold_bonus: Option<(f64, f64)>,
    /// 仅作用于计算技能的设施计数，不改变真实房间或电力。
    pub(crate) extra_power_facilities: i64,
    /// 集群狩猎的每名制造站深海猎人效率和单站上限。
    pub(crate) abyssal_manufacture: Option<(f64, f64)>,
    pub(crate) room_products: HashMap<String, ControlRoomProducts>,
    /// `buff.meeting.speedUp`：会客室线索搜集速度。
    pub meeting_speed_up: f64,
    /// `buff.training.speed`：训练室专精速度。
    pub training_speed: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct ControlRoomProducts {
    pub speed: f64,
    pub gold_speed: f64,
    pub experience_speed: f64,
    pub order_limit: i64,
}

fn room_product_family(buff: &ActiveBuff, local_trade_threshold: bool) -> Option<&'static str> {
    match buff_group_key(&buff.buff_id) {
        "control_mp_psk" | "control_prod_fraction" | "control_bd_spd" => Some("MANUFACTURE"),
        "control_tra_limit&spd" | "control_tra_limit&spd2" => Some("TRADING"),
        "control_tra_limit&spd3" if local_trade_threshold => Some("TRADING"),
        _ => None,
    }
}

/// 作用于目标房间内成员的中枢技能；与全局速度加成分开。
fn control_room_products(
    slots: &[(String, String, i64, Vec<i64>)],
    control_members: &[(i64, String)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    package: &Package,
    local_trade_threshold: bool,
    select_highest_per_family: bool,
) -> HashMap<String, ControlRoomProducts> {
    let source: Vec<&ActiveBuff> = if select_highest_per_family {
        let mut selected = BTreeMap::<(i64, String), &ActiveBuff>::new();
        for (inst, _) in control_members {
            for buff in active.get(inst).into_iter().flatten() {
                if room_product_family(buff, local_trade_threshold).is_none() {
                    continue;
                }
                let key = (*inst, buff.family().as_str().to_owned());
                selected
                    .entry(key)
                    .and_modify(|previous| {
                        if (buff.cond_phase, buff.cond_level, buff.buff_id.as_str())
                            > (previous.cond_phase, previous.cond_level, previous.buff_id.as_str())
                        {
                            *previous = buff;
                        }
                    })
                    .or_insert(buff);
            }
        }
        selected.into_values().collect()
    } else {
        control_members
            .iter()
            .filter_map(|(inst, _)| active.get(inst))
            .flatten()
            .collect()
    };
    let modifiers: Vec<_> = source
        .into_iter()
        .filter_map(|buff| {
            let target = room_product_family(buff, local_trade_threshold)?;
            let desc = buff.description.as_str();
            let (kind, term) = parse_faction_term(desc)?;
            let tag = match kind {
                FactionKind::Group => "g",
                FactionKind::Nation => "nation",
                FactionKind::Tag => "tag",
            };
            let names = crate::room_speed::term_member_names(package, &format!("cc.{tag}.{term}"));
            Some((target, names, kind, term, buff))
        })
        .collect();
    if modifiers.is_empty() {
        return HashMap::new();
    }
    let mut result = HashMap::new();
    for (slot, room, _, members) in slots {
        let mut products = ControlRoomProducts::default();
        for (target, names, kind, term, buff) in &modifiers {
            if room != target {
                continue;
            }
            let count = members
                .iter()
                .filter_map(|inst| char_ids.get(inst))
                .filter(|id| {
                    if names.is_empty() {
                        char_in_faction(package, id, *kind, term)
                    } else {
                        package
                            .record("character_table", "Characters", id)
                            .and_then(|row| row.str("Name"))
                            .is_some_and(|name| names.iter().any(|candidate| candidate == name))
                    }
                })
                .count();
            if count == 0 {
                continue;
            }
            let desc = &buff.description;
            let percents = parse_percent_values(desc);
            let Some(speed) = percents.first() else {
                continue;
            };
            if buff_group_key(&buff.buff_id) == "control_tra_limit&spd3" {
                let need = parse_vup_values(desc).first().copied().unwrap_or(0.0);
                if need > 0.0 && count as f64 >= need {
                    products.speed += speed;
                }
                continue;
            }
            if buff.buff_id.starts_with("control_mp_psk") {
                products.experience_speed += speed * count as f64;
                products.gold_speed += percents.get(1).copied().unwrap_or(0.0) * count as f64;
            } else {
                products.speed += speed * count as f64;
            }
            if let Some((_, value)) = desc
                .split_once("订单上限")
                .and_then(|(_, tail)| parse_next_stat_tag(tail))
            {
                products.order_limit = products
                    .order_limit
                    .saturating_add((value as i64).saturating_mul(count as i64));
            }
        }
        if products != ControlRoomProducts::default() {
            result.insert(slot.clone(), products);
        }
    }
    result
}

/// 其他设施（room2）心情恢复作用域，官方键名与存档一致。
const OTHER_FACILITY_ROOMS: [&str; 5] = ["power", "manufacture", "trading", "hire", "meeting"];
/// 部分设施（room1）：发电/人力/会客。
const PARTIAL_FACILITY_ROOMS: [&str; 3] = ["power", "hire", "meeting"];
/// 「魔王」关键词对应的干员（阿米娅本体与近卫形态）。
const MOWANG_CHARS: [&str; 2] = ["char_002_amiya", "char_1001_amiya2"];
/// 控制中枢心情类 buff 前缀（`_double`/`_reset` 另有特判，不在此族）。
const CONTROL_MOOD_COST_PREFIX: &str = "control_mp_cost";
const CONTROL_EXPANSION: &[&str] = &["building", "controlMoodExpansionSince"];
const CONTROL_FACTION_MOOD: &[&str] = &["building", "controlFactionMoodSince"];
const CONTROL_TRADE_THRESHOLD: &[&str] = &["building", "controlTradeThresholdSince"];
const CONTROL_TRAINING_SCOPE: &[&str] = &["building", "controlTrainingScopeSince"];
const CONTROL_STATIC_SKILL_SCOPE: &[&str] = &["building", "controlStaticSkillScopeSince"];
const CONTROL_FACTION_ROSTER: &[&str] = &["building", "controlFactionRosterSince"];

pub fn control_faction_roster_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_FACTION_ROSTER).is_some()
}

pub fn enable_control_faction_roster(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, CONTROL_FACTION_ROSTER, now)?;
    Ok(())
}

pub fn control_expansion_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_EXPANSION).is_some()
}

pub fn enable_control_expansion(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, CONTROL_EXPANSION, now)?;
    Ok(())
}

pub fn control_faction_mood_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_FACTION_MOOD).is_some()
}

pub fn enable_control_faction_mood(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, CONTROL_FACTION_MOOD, now)?;
    Ok(())
}

pub fn control_trade_threshold_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_TRADE_THRESHOLD).is_some()
}

pub fn enable_control_trade_threshold(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, CONTROL_TRADE_THRESHOLD, now)?;
    Ok(())
}
pub fn control_training_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_TRAINING_SCOPE).is_some()
}

pub fn enable_control_training_scope(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !control_training_scope_enabled(state) {
        crate::ext::ext_set_i64(state, CONTROL_TRAINING_SCOPE, now)?;
    }
    Ok(())
}

pub fn control_static_skill_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, CONTROL_STATIC_SKILL_SCOPE).is_some()
}

pub fn enable_control_static_skill_scope(
    state: &mut PlayerState,
    now: i64,
) -> Result<(), RuleError> {
    if !control_static_skill_scope_enabled(state) {
        crate::ext::ext_set_i64(state, CONTROL_STATIC_SKILL_SCOPE, now)?;
    }
    crate::building_skills::enable_activity_room_exclusion(state, now)?;
    Ok(())
}


/// 控制中枢全局生产系数：buffId 前缀 → 目标房间（与参考实现 `CONTROL_TARGET_PREFIX` 同口径）。
fn control_target_room(buff_id: &str) -> Option<&'static str> {
    const TABLE: &[(&str, &'static str)] = &[
        ("control_prod_", "MANUFACTURE"),
        ("control_token_prod_", "MANUFACTURE"),
        ("control_bd_spd", "MANUFACTURE"),
        ("control_tra_", "TRADING"),
        ("control_token_tra_", "TRADING"),
        ("control_dorm_", "DORMITORY"),
        ("control_upMeeting", "MEETING"),
        ("control_meeting", "MEETING"),
        ("control_train_spd", "TRAINING"),
        ("control_hire_", "HIRE"),
        ("control_mp_bd&trade", "TRADING"),
        ("control_mp&meet_spd", "MEETING"),
    ];
    TABLE
        .iter()
        .find(|(prefix, _)| buff_id.starts_with(prefix))
        .map(|(_, room)| *room)
}

/// 中文房间名 → 房间类型（条件技能描述里的「进驻在<X>的干员」）。
fn room_name_to_type(text: &str) -> Option<&'static str> {
    const TABLE: &[(&str, &'static str)] = &[
        ("制造站", "MANUFACTURE"),
        ("贸易站", "TRADING"),
        ("会客室", "MEETING"),
        ("发电站", "POWER"),
        ("宿舍", "DORMITORY"),
        ("办公室", "HIRE"),
        ("训练室", "TRAINING"),
        ("加工站", "WORKSHOP"),
        ("控制中枢", "CONTROL"),
    ];
    TABLE
        .iter()
        .find(|(name, _)| text.contains(name))
        .map(|(_, room)| *room)
}

/// 基建在岗干员分布（控制中枢全局系数的条件技能计数用）。
#[derive(Debug, Clone, Default)]
struct RoomOccupancy {
    /// 每个房间槽位：(房间类型, 在岗干员 charId)。
    slots: Vec<(String, Vec<String>)>,
    training_specialization: bool,
    faction_roster: bool,
}
fn training_specialization_active(state: &mut PlayerState, slot: &str, members: &[i64]) -> bool {
    if state.get_i64(&["building", "rooms", "TRAINING", slot, "trainee", "state"]) != Some(1) {
        return false;
    }
    state
        .get_i64(&["building", "rooms", "TRAINING", slot, "trainee", "charInstId"])
        .filter(|inst| members.contains(inst))
        .is_some_and(|_| {
            state
                .get_i64(&["building", "rooms", "TRAINING", slot, "trainee", "targetSkill"])
                .is_some_and(|skill| (0..=2).contains(&skill))
        })
}


impl RoomOccupancy {
    fn matches_faction(&self, package: &Package, char_id: &str, kind: FactionKind, term: &str) -> bool {
        // “异格”按档案标记，其他技能名单有定义时不扩大到整国或整队。
        if self.faction_roster && !(kind == FactionKind::Group && term.eq_ignore_ascii_case("sp")) {
            matches_faction_roster(package, char_id, kind, term)
        } else {
            char_in_faction(package, char_id, kind, term)
        }
    }

    fn members(&self) -> impl Iterator<Item = &str> + '_ {
        self.slots
            .iter()
            .flat_map(|(_, chars)| chars.iter().map(|char_id| char_id.as_str()))
    }

    /// 基建内在岗干员里属于该派系的人数。
    fn members_matching(&self, package: &Package, kind: FactionKind, term: &str) -> usize {
        self.members()
            .filter(|char_id| self.matches_faction(package, char_id, kind, term))
            .count()
    }

    fn members_matching_except_room(
        &self,
        package: &Package,
        kind: FactionKind,
        term: &str,
        excluded_room: &str,
    ) -> usize {
        self.slots
            .iter()
            .filter(|(room, _)| room != excluded_room)
            .flat_map(|(_, chars)| chars)
            .filter(|char_id| self.matches_faction(package, char_id, kind, term))
            .count()
    }

    /// 指定房间类型内属于该派系的人数（各槽位合计）。
    fn room_members_matching(
        &self,
        room: &str,
        package: &Package,
        kind: FactionKind,
        term: &str,
    ) -> usize {
        self.slots
            .iter()
            .filter(|(room_type, _)| room_type == room)
            .map(|(_, chars)| {
                chars
                    .iter()
                    .filter(|char_id| self.matches_faction(package, char_id, kind, term))
                    .count()
            })
            .sum()
    }

    /// 指定房间类型里「该派系人数 ≥ need」的槽位数（「每个存在 N 名…的贸易站」）。
    fn rooms_with_at_least(
        &self,
        room: &str,
        package: &Package,
        kind: FactionKind,
        term: &str,
        need: usize,
    ) -> usize {
        self.slots
            .iter()
            .filter(|(room_type, _)| room_type == room)
            .filter(|(_, chars)| {
                chars
                    .iter()
                    .filter(|char_id| self.matches_faction(package, char_id, kind, term))
                    .count()
                    >= need
            })
            .count()
    }
}

/// 描述里所有带 `%` 的数值（`<@cc.vup>+2%</>` → 0.02、`<@cc.vdown>-15%</>` → -0.15）。
pub fn parse_percent_values(description: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut rest = description;
    loop {
        let up = rest.find("<@cc.vup>").map(|pos| (pos, "<@cc.vup>".len()));
        let down = rest
            .find("<@cc.vdown>")
            .map(|pos| (pos, "<@cc.vdown>".len()));
        let (start, tag_len) = match (up, down) {
            (None, None) => break,
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (Some(a), Some(b)) => {
                if a.0 <= b.0 {
                    a
                } else {
                    b
                }
            }
        };
        let after = &rest[start + tag_len..];
        let Some(end) = after.find('<') else { break };
        let raw = after[..end].trim();
        if let Some(number) = raw.strip_suffix('%') {
            if let Ok(value) = number.trim().parse::<f64>() {
                out.push(value / 100.0);
            }
        }
        rest = &after[end..];
    }
    out
}

/// 资源点消费型控制系数：`每有 N 点 <$cc.bd_x> … +M%`。
///
/// 返回 `(资源标签, floor(池/步长) × M)`；标签保留 `bd_` 前缀，与 resource_points 的池键一致。
fn resource_scaled_control_value(
    description: &str,
    pool: &HashMap<String, i64>,
) -> Option<(String, f64)> {
    let every = description.find("每有")?;
    let step = parse_vup_values(&description[every..]).first().copied()?;
    if step <= 0.0 {
        return None;
    }
    let tag_start = description.find("<$cc.bd_")? + "<$cc.".len();
    let rest = &description[tag_start..];
    let tag_end = rest.find('>')?;
    let tag = rest[..tag_end].to_string();
    let percent = parse_percent_values(&rest[tag_end + 1..])
        .into_iter()
        .next()?;
    let points = pool.get(&tag).copied().unwrap_or(0).max(0) as f64;
    Some((tag, (points / step).floor() * percent))
}

/// 一条控制中枢生产系数技能的取值（目标房间 + 小数比例）。
///
/// 描述条件支持：`当与<派系>干员一起工作`（token 类）、`如果有 N 台以上<tag>进驻在发电站`、
/// `每个存在 N 名<派系>干员的贸易站`、`每个进驻在<房间>的<派系>干员`、
/// `基建内每有 1 名<派系>干员`（可带「最多 +X%」上限）。另支持资源点步进
/// （`control_mp_bd&trade`、`control_prod_bd_spd`）与外势/实地二选一；其余阈值/指定干员类
/// 无法识别时按 0 处理（记录在模块偏离清单）。
fn control_coefficient_value(
    buff: &ActiveBuff,
    self_inst: i64,
    members: &[(i64, String)],
    occupancy: &RoomOccupancy,
    package: &Package,
    pool: &HashMap<String, i64>,
    elapsed: bool,
    control_training_scope: bool,
    activity_room_exclusion: bool,
    control_static_skill_scope: bool,
) -> Option<(&'static str, f64)> {
    let target = control_target_room(&buff.buff_id)?;
    let description = buff.description.as_str();
    let percentages = parse_percent_values(description);
    let current_control_scope = elapsed || control_static_skill_scope;
    if buff.buff_id.starts_with("control_train_spd") && control_training_scope {
        let value = if occupancy.training_specialization {
            percentages.first().copied()?
        } else {
            0.0
        };
        return Some((target, value));
    }
    if current_control_scope && buff.buff_id.starts_with("control_meeting&ord") {
        let name = keyword_text(description.split_once("时，当")?.1)?;
        let present = occupancy
            .slots
            .iter()
            .filter(|(room, _)| room == "MEETING")
            .flat_map(|(_, chars)| chars)
            .any(|id| {
                package
                    .record("character_table", "Characters", id)
                    .and_then(|record| record.str("Name"))
                    == Some(name)
            });
        return Some((target, if present { *percentages.first()? } else { 0.0 }));
    }
    if current_control_scope && buff.buff_id.starts_with("control_meeting&mp_cost") {
        let term = description
            .split_once('；')
            .map(|(first, _)| first)
            .unwrap_or(description);
        let (kind, faction) = parse_faction_term(term)?;
        let count = if activity_room_exclusion {
            occupancy.members_matching_except_room(package, kind, faction, "PRIVATE")
        } else {
            occupancy.members_matching(package, kind, faction)
        } as f64;
        let rate = *percentages.first()?;
        return Some((
            target,
            (count * rate).min(*percentages.get(1).unwrap_or(&f64::INFINITY)),
        ));
    }
    if current_control_scope && buff.buff_id.starts_with("control_mp&meet_spd") {
        let partner = keyword_text(description)?;
        let matched = members
            .iter()
            .filter(|(inst, _)| *inst != self_inst)
            .any(|(_, id)| {
                package
                    .record("character_table", "Characters", id)
                    .and_then(|record| record.str("Name"))
                    == Some(partner)
            });
        return Some((target, if matched { *percentages.first()? } else { 0.0 }));
    }
    if buff.buff_id.starts_with("control_prod_bd_spd") {
        let every = description.find("每有")?;
        let base = parse_percent_values(&description[..every])
            .first()
            .copied()
            .unwrap_or(0.0);
        let (_, scaled) = resource_scaled_control_value(description, pool)?;
        return Some(("MANUFACTURE_GOLD", base + scaled));
    }
    if buff.buff_id.starts_with("control_mp_bd&trade") {
        let (_, scaled) = resource_scaled_control_value(description, pool)?;
        return Some((target, scaled));
    }
    if buff.buff_id.starts_with("control_prod_tra_spd") {
        let trading = percentages.first().copied().unwrap_or(0.0);
        let manufacture = percentages.get(1).copied().unwrap_or(0.0);
        let external = pool.get("bd_wang_1").copied().unwrap_or(0);
        let field = pool.get("bd_wang_2").copied().unwrap_or(0);
        return Some(if external >= field {
            ("TRADING", trading)
        } else {
            ("MANUFACTURE", manufacture)
        });
    }
    let base = percentages.first().copied()?;
    // token 类：「当与 X 干员进驻控制中枢一起工作时」。
    if description.contains("当与") && description.contains("一起工作") {
        let (kind, term) = parse_faction_term(description)?;
        // 「一起工作」指的是另一名干员（持有者自身属该派系时不算）。
        let matched = members.iter().any(|(inst, char_id)| {
            *inst != self_inst && occupancy.matches_faction(package, char_id, kind, term)
        });
        return Some((target, if matched { base } else { 0.0 }));
    }
    // 数量门槛类：「如果有 2 台以上<tag>进驻在发电站」。
    if description.contains("台以上") {
        let met = if current_control_scope {
            let (prefix, _) = description.split_once("台以上")?;
            let need = keyword_text(prefix)?.parse::<usize>().ok()?;
            let count = occupancy
                .slots
                .iter()
                .filter(|(room, _)| room == "POWER")
                .flat_map(|(_, ids)| ids)
                .filter(|id| matches_described_faction(package, id, description))
                .count();
            count >= need
        } else {
            let need = parse_vup_values(description)
                .first()
                .copied()
                .unwrap_or(0.0);
            let (kind, term) = parse_faction_term(description)?;
            occupancy.room_members_matching("POWER", package, kind, term) as f64 >= need
        };
        return Some((target, if met { base } else { 0.0 }));
    }
    // 房间计数类：「每个存在 3 名<派系>干员的贸易站」。
    if description.contains("每个存在") {
        let need = parse_vup_values(description)
            .first()
            .copied()
            .unwrap_or(0.0);
        let (kind, term) = parse_faction_term(description)?;
        let room = room_name_to_type(description).unwrap_or(target);
        let rooms = occupancy.rooms_with_at_least(room, package, kind, term, need as usize);
        return Some((target, base * rooms as f64));
    }
    // 房间派系计数类：「每个进驻在制造站的<派系>干员」。
    if description.contains("每个进驻在") {
        let (kind, term) = parse_faction_term(description)?;
        let room = room_name_to_type(description).unwrap_or(target);
        let count = occupancy.room_members_matching(room, package, kind, term);
        return Some((target, base * count as f64));
    }
    // 全基建派系计数类：「基建内（不包含副手…）每有 1 名<派系>干员」，可带上限。
    if description.contains("每有")
        && description.contains("干员")
        && !description.contains("热情值")
    {
        let (kind, term) = parse_faction_term(description)?;
        let count = occupancy.members_matching(package, kind, term);
        let mut value = base * count as f64;
        if let Some(cap) = percentages.get(1).copied() {
            value = value.min(cap);
        }
        return Some((target, value));
    }
    // 其余带条件的变体（阈值、指定干员入驻、外势/实地比较等）暂不计入。
    if description.contains("当") || description.contains("若") || description.contains("小于")
    {
        return Some((target, 0.0));
    }
    Some((target, base))
}

/// 派系/阵营关键词种类（官方富文本 `<$cc.g.X>` / `<$cc.tag.X>` / `<$cc.nation.X>`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FactionKind {
    Group,
    Tag,
    Nation,
}

/// 从描述里解析派系关键词（如 `<$cc.g.sp>` → ("sp")）。
fn parse_faction_term(description: &str) -> Option<(FactionKind, &str)> {
    let candidates = [
        ("<$cc.g.", FactionKind::Group),
        ("<$cc.tag.", FactionKind::Tag),
        ("<$cc.nation.", FactionKind::Nation),
    ];
    let mut best: Option<(usize, FactionKind, &str)> = None;
    for (prefix, kind) in candidates {
        let Some(start) = description.find(prefix) else {
            continue;
        };
        let rest = &description[start + prefix.len()..];
        let Some(end) = rest.find('>') else { continue };
        if best.map(|(pos, _, _)| start < pos).unwrap_or(true) {
            best = Some((start, kind, &rest[..end]));
        }
    }
    best.map(|(_, kind, term)| (kind, term))
}

/// 干员是否属于派系关键词（sp=异格，g=GroupId，tag=TeamId，nation=NationId）。
fn char_in_faction(package: &Package, char_id: &str, kind: FactionKind, term: &str) -> bool {
    let Some(rec) = package.record("character_table", "Characters", char_id) else {
        return false;
    };
    match kind {
        FactionKind::Group => {
            if term.eq_ignore_ascii_case("sp") {
                return rec.bool("IsSpChar").unwrap_or(false);
            }
            rec.str("GroupId")
                .map(|group| group.eq_ignore_ascii_case(term))
                .unwrap_or(false)
        }
        FactionKind::Tag => rec
            .str("TeamId")
            .map(|team| team.eq_ignore_ascii_case(term))
            .unwrap_or(false),
        FactionKind::Nation => rec
            .str("NationId")
            .map(|nation| nation.eq_ignore_ascii_case(term))
            .unwrap_or(false),
    }
}

pub(crate) fn matches_described_faction(package: &Package, char_id: &str, desc: &str) -> bool {
    parse_faction_term(desc)
        .is_some_and(|(kind, term)| matches_faction_roster(package, char_id, kind, term))
}

fn matches_faction_roster(package: &Package, char_id: &str, kind: FactionKind, term: &str) -> bool {
    let namespace = match kind {
        FactionKind::Group => "g",
        FactionKind::Nation => "nation",
        FactionKind::Tag => "tag",
    };
    let names = crate::room_speed::term_member_names(package, &format!("cc.{namespace}.{term}"));
    if names.is_empty() {
        char_in_faction(package, char_id, kind, term)
    } else {
        package
            .record("character_table", "Characters", char_id)
            .and_then(|row| row.str("Name"))
            .is_some_and(|name| names.iter().any(|candidate| candidate == name))
    }
}

/// 由中枢成员的激活技能行计算线格式投影值。
///
/// 规则（官方存档实测口径）：
/// - `control_mp_cost*`（不含 double/reset）：`global.apCost` 取「各持有者总量」的最大值，
///   逐干员 `apCost[inst]` 取各持有者总量之和（真实存档 3 名 `&faction[900]` 持有者
///   → global 25、逐干员 75）；
/// - 描述含「每个 <派系> 干员」时按中枢内该派系人数计数（异格/龙门近卫局…由 character_table 判定）；
/// - `其他设施` → room2 五类房间 +值（含「魔王进驻中枢时额外」）；`部分设施` → room1 三类；
/// - `control_dorm_rec*` → `dormitory.recover`。
///
/// 资源点计数由 `resource_scaled_control_value` 按实时池求值；贵金属专用制造系数单独保存，
/// 避免被错误应用到作战记录/基建材料配方。
fn control_projection_from_active(
    members: &[(i64, String)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: &Package,
    dorm_global: f64,
    occupancy: &RoomOccupancy,
    control_training_scope: bool,
    activity_room_exclusion: bool,
    control_static_skill_scope: bool,
    pool: &HashMap<String, i64>,
    elapsed: bool,
    expand_control_skills: bool,
    faction_recovery: bool,
    local_trade_threshold: bool,
) -> ControlProjection {
    let current_control_scope = elapsed || control_static_skill_scope;
    let has_mowang = members
        .iter()
        .any(|(_, char_id)| MOWANG_CHARS.contains(&char_id.as_str()));
    let mut holder_totals: Vec<f64> = Vec::new();
    let mut faction_bonus: HashMap<i64, f64> = HashMap::new();
    let mut other_facility = 0.0_f64;
    let mut partial_facility = 0.0_f64;
    let mut lonely = false;
    let mut expanded = 0.0_f64;
    let expandable = if expand_control_skills {
        crate::room_speed::term_member_names(package, "cc.c.skill")
    } else {
        Vec::new()
    };
    for (inst, _char_id) in members {
        let Some(buffs) = active.get(inst) else {
            continue;
        };
        let mut best: HashMap<String, f64> = HashMap::new();
        let mut expandable_best: HashMap<&str, f64> = HashMap::new();
        for buff in buffs {
            let id = buff.buff_id.as_str();
            let desc = buff.description.as_str();
            let values = parse_vup_values(desc);
            let Some(base) = values.first().copied() else {
                continue;
            };
            let global_recovery = id.starts_with(CONTROL_MOOD_COST_PREFIX)
                || (current_control_scope
                    && (id.starts_with("control_mp_aegir2")
                        || id.starts_with("control_allCost_condChar")));
            if global_recovery
                && !id.starts_with("control_mp_cost_double")
                && !id.starts_with("control_mp_cost_reset")
            {
                if !desc.contains("控制中枢内") || desc.contains("每有") {
                    continue;
                }
                if id.starts_with("control_allCost_condChar") {
                    let partner = desc
                        .split_once("当与")
                        .and_then(|(_, tail)| tail.split_once("<@cc.kw>"))
                        .and_then(|(_, tail)| tail.split_once("</>"))
                        .map(|(name, _)| name);
                    let Some(partner) = partner else { continue };
                    let paired = members.iter().any(|(other_inst, other_id)| {
                        other_inst != inst
                            && package
                                .record("character_table", "Characters", other_id)
                                .and_then(|record| record.str("Name"))
                                == Some(partner)
                    });
                    if !paired {
                        continue;
                    }
                }
                let mut value = base;
                if faction_recovery && buff_group_key(id) == "control_mp_cost&faction2" {
                    let eligible: Vec<_> = members
                        .iter()
                        .filter(|(_, char_id)| matches_described_faction(package, char_id, desc))
                        .map(|(inst, _)| *inst)
                        .collect();
                    let count = eligible.len() as f64;
                    // 2.7.91 文案的 0.2 实为同派系追加量；全员量经 PRTS《吽》r446454 校注为 0.05。
                    value = 0.05 * count;
                    for member in eligible {
                        *faction_bonus.entry(member).or_default() += base * count;
                    }
                } else if desc.contains("每个") {
                    if let Some((kind, term)) = parse_faction_term(desc) {
                        let count = members
                            .iter()
                            .filter(|(_, other)| occupancy.matches_faction(package, other, kind, term))
                            .count();
                        value = base * count as f64;
                    }
                }
                let group = buff_group_key(id).to_string();
                if !expandable.is_empty()
                    && package
                        .record(BUILDING_TABLE, BUFFS_CONTAINER, id)
                        .and_then(|row| row.str("BuffName"))
                        .is_some_and(|name| expandable.iter().any(|eligible| eligible == name))
                {
                    let entry = expandable_best.entry(buff_group_key(id)).or_default();
                    *entry = entry.max(value);
                }
                let entry = best.entry(group).or_insert(f64::MIN);
                if value > *entry {
                    *entry = value;
                }
                continue;
            }
            if desc.contains("其他设施") {
                let mut value = base;
                if current_control_scope && id.starts_with("control_mp_bd_cost_expand") {
                    if let Some([step, extra, ..]) = desc
                        .split_once("每有")
                        .map(|(_, clause)| parse_vup_values(clause))
                        .as_deref()
                    {
                        if *step > 0.0 {
                            value += (pool.get("bd_b1").copied().unwrap_or(0).max(0) as f64 / step)
                                .floor()
                                * extra;
                        }
                    }
                }
                if desc.contains("魔王") && has_mowang {
                    if let Some(extra) = values.get(1).copied() {
                        value += extra;
                    }
                }
                other_facility = other_facility.max(value);
            } else if desc.contains("部分设施") {
                partial_facility = partial_facility.max(base);
                lonely |= expand_control_skills && buff_group_key(id) == "control_mp_lonely";
            }
        }
        expanded += expandable_best.values().sum::<f64>();
        let total: f64 = best.values().copied().filter(|v| *v > f64::MIN).sum();
        holder_totals.push(total);
    }
    let global_points = holder_totals
        .iter()
        .copied()
        .fold(0.0_f64, |acc, value| acc.max(value));
    let stacked_points: f64 = holder_totals.iter().sum();
    let mut room_ap_costs = Vec::with_capacity(OTHER_FACILITY_ROOMS.len());
    for room in OTHER_FACILITY_ROOMS {
        let partial = if PARTIAL_FACILITY_ROOMS.contains(&room) { partial_facility } else { 0.0 };
        let points = other_facility.max(partial + if lonely { expanded } else { 0.0 });
        room_ap_costs.push((room, points_to_scale(points)));
    }
    // 生产系数（control_prod/tra/meeting/hire/train）：同种效果取最高后跨技能求和。
    let mut prod_best: HashMap<&'static str, HashMap<String, f64>> = HashMap::new();
    let mut hire_threshold_bonus: Option<(f64, f64)> = None;
    let mut extra_power_facilities = 0_i64;
    let mut abyssal_manufacture: Option<(f64, f64)> = None;
    for (inst, _char_id) in members {
        let Some(buffs) = active.get(inst) else {
            continue;
        };
        for buff in buffs {
            if buff.buff_id.starts_with(CONTROL_MOOD_COST_PREFIX) {
                continue;
            }
            if current_control_scope && room_product_family(buff, local_trade_threshold).is_some() {
                continue;
            }
            let desc = buff.description.as_str();
            if current_control_scope && buff.buff_id.starts_with("control_mp_aegir2") {
                if let Some(term) = desc
                    .split_once("<$cc.c.abyssal2_")
                    .and_then(|(_, tail)| tail.split_once('>'))
                    .map(|(code, _)| format!("cc.c.abyssal2_{code}"))
                    .and_then(|term| package.record("gamedata_const", "TermDescriptionDict", &term))
                    .and_then(|record| record.str("Description"))
                {
                    if let [per, cap, ..] = parse_percent_values(term).as_slice() {
                        if abyssal_manufacture.is_none_or(|(previous, _)| *per > previous) {
                            abyssal_manufacture = Some((*per, *cap));
                        }
                    }
                }
                continue;
            }
            if current_control_scope && buff_group_key(&buff.buff_id) == "control_hire_spd" {
                if let [threshold, bonus, ..] = parse_percent_values(desc).as_slice() {
                    if hire_threshold_bonus.is_none_or(|(_, previous)| *bonus > previous) {
                        hire_threshold_bonus = Some((*threshold, *bonus));
                    }
                }
                continue;
            }
            if current_control_scope && buff.buff_id.starts_with("control_pow_bot") {
                if let Some(name) = keyword_text(desc) {
                    if occupancy.slots.iter().any(|(room, chars)| {
                        room == "POWER"
                            && chars.iter().any(|id| {
                                package
                                    .record("character_table", "Characters", id)
                                    .and_then(|record| record.str("Name"))
                                    == Some(name)
                            })
                    }) {
                        if let Some(count) = parse_vup_values(desc).first() {
                            extra_power_facilities = extra_power_facilities.max(*count as i64);
                        }
                    }
                }
                continue;
            }
            let Some((target, value)) = control_coefficient_value(
                buff,
                *inst,
                members,
                occupancy,
                package,
                pool,
                elapsed,
                control_training_scope,
                activity_room_exclusion,
                control_static_skill_scope,
            )
            else {
                continue;
            };
            let group = buff_group_key(&buff.buff_id).to_string();
            let entry = prod_best
                .entry(target)
                .or_default()
                .entry(group)
                .or_insert(f64::MIN);
            if value > *entry {
                *entry = value;
            }
        }
    }
    let mut prod_totals: HashMap<&'static str, f64> = HashMap::new();
    for (target, groups) in prod_best {
        let total: f64 = groups
            .values()
            .copied()
            .filter(|value| *value > f64::MIN)
            .sum();
        prod_totals.insert(target, total);
    }
    ControlProjection {
        global_ap_cost: points_to_scale(global_points),
        per_inst_ap_cost: members
            .iter()
            .map(|(inst, _)| {
                let personal = faction_bonus.get(inst).copied().unwrap_or(0.0);
                (*inst, points_to_scale(stacked_points + personal))
            })
            .collect(),
        room_ap_costs,
        dorm_recover: points_to_scale(dorm_global),
        manufacture_speed: prod_totals.get("MANUFACTURE").copied().unwrap_or(0.0),
        manufacture_gold_speed: prod_totals.get("MANUFACTURE_GOLD").copied().unwrap_or(0.0),
        trading_speed: prod_totals.get("TRADING").copied().unwrap_or(0.0),
        hire_speed: prod_totals.get("HIRE").copied().unwrap_or(0.0),
        hire_threshold_bonus,
        extra_power_facilities,
        abyssal_manufacture,
        room_products: HashMap::new(),
        meeting_speed_up: prod_totals.get("MEETING").copied().unwrap_or(0.0),
        training_speed: prod_totals.get("TRAINING").copied().unwrap_or(0.0),
    }
}

/// 写控制中枢线格式投影（`rooms.CONTROL[slotId].buff`）。
///
/// 心情字段：`global.apCost`、逐干员 `apCost`、各房间 `apCost`、`dormitory.recover`；
/// 生产系数：制造/贸易 `speed`、会客 `speedUp`、训练 `speed`（小数比例，官方存档同样口径）。
/// `hire.spUp{base,up}`、`sSpeed`/`roomSpeed` 等子字段仍未投影（记录在模块偏离清单）。
fn write_control_projection(
    state: &mut PlayerState,
    slot_id: &str,
    projection: &ControlProjection,
) -> Result<usize, RuleError> {
    let slot_key = slot_id.to_string();
    let base = ["building", "rooms", "CONTROL", slot_key.as_str(), "buff"];
    let mut written = 0_usize;
    let global_path: Vec<&str> = base.iter().copied().chain(["global", "apCost"]).collect();
    written += write_i64_count(state, &global_path, projection.global_ap_cost)?;
    for (inst, value) in &projection.per_inst_ap_cost {
        let inst_key = inst.to_string();
        let path: Vec<&str> = base
            .iter()
            .copied()
            .chain(["apCost", inst_key.as_str()])
            .collect();
        written += write_i64_count(state, &path, *value)?;
    }
    for (room, value) in &projection.room_ap_costs {
        let path: Vec<&str> = base.iter().copied().chain([*room, "apCost"]).collect();
        written += write_i64_count(state, &path, *value)?;
    }
    let dorm_path: Vec<&str> = base
        .iter()
        .copied()
        .chain(["dormitory", "recover"])
        .collect();
    written += write_i64_count(state, &dorm_path, projection.dorm_recover)?;
    let speed_fields: [(&str, &str, f64); 4] = [
        (
            "manufacture",
            "speed",
            projection.manufacture_speed + projection.manufacture_gold_speed,
        ),
        ("trading", "speed", projection.trading_speed),
        ("meeting", "speedUp", projection.meeting_speed_up),
        ("training", "speed", projection.training_speed),
    ];
    for (room, field, value) in speed_fields {
        let path: Vec<&str> = base.iter().copied().chain([room, field]).collect();
        written += write_f64_count(state, &path, value)?;
    }
    Ok(written)
}

/// 写 f64 字段（值不同才算变更，1e-9 内视为同值），返回是否写入。
fn write_f64_count(state: &mut PlayerState, path: &[&str], value: f64) -> Result<usize, RuleError> {
    if let Some(current) = state.get(path).and_then(|stored| stored.as_f64()) {
        if (current - value).abs() < 1e-9 {
            return Ok(0);
        }
    }
    state
        .set_value(path, serde_json::Value::from(value))
        .map(|_| 1)
        .map_err(|err| RuleError::internal(err.to_string()))
}

/// 写 i64 字段（值不同才算变更），返回是否写入。
fn write_i64_count(state: &mut PlayerState, path: &[&str], value: i64) -> Result<usize, RuleError> {
    if state.get_i64(path) == Some(value) {
        return Ok(0);
    }
    state
        .set_i64(path, value)
        .map(|_| 1)
        .map_err(|err| RuleError::internal(err.to_string()))
}

/// 房间级心情消耗修正投影 `rooms.<type>.<slot>.buff.apCost.self[<inst>]`。
///
/// 官方线格式（真实存档实测）：键为干员实例 id，值为「点/小时 × 100」的**消耗减少量**
/// （正数 = 消耗变少）。例：`manu_formula_spd&cost` 的 `心情每小时消耗 +0.25` → `-25`；
/// `trade_ord_spd&cost` 的 `心情每小时消耗 -0.25` → `+25`；`power_rec_spd&cost` 的
/// `心情每小时消耗 -0.52` → `+52`。
///
/// 只投影输出房的 `self` 子表；回收站从基建载荷版本 27 起启用。`all`（房间级全体减免）暂留，
/// `single/exclude` 属宿舍（已由宿舍投影处理），`TRAINING` 的 `apCost` 是数字（不处理）。
/// 换班/涣散后不在目标集合里的旧条目写 0 而不是删除：delta 只表达「改路径」，
/// 写 0 与官方的「条目缺失」语义等价（客户端按 0 处理）。
const COST_ROOM_TYPES: [&str; 6] = [
    "MANUFACTURE",
    "TRADING",
    "HIRE",
    "POWER",
    "MEETING",
    "RECYCLE",
];

fn is_cost_room(room_type: &str) -> bool {
    COST_ROOM_TYPES.contains(&room_type)
}

/// 扫 roomSlots 得到「需要投影心情消耗修正」的房间槽位（槽位名, 房间类型, 成员）。
fn cost_room_slots(state: &mut PlayerState) -> Vec<(String, String, Vec<i64>)> {
    let Some(slot_keys) = state.object_keys(&["building", "roomSlots"]) else {
        return Vec::new();
    };
    let recycle_cost_projection = crate::recycle::mood_cost_projection_enabled(state);
    let mut out = Vec::new();
    for slot_id in slot_keys {
        let room_type = state
            .get_str(&["building", "roomSlots", slot_id.as_str(), "roomId"])
            .unwrap_or_default();
        if !is_cost_room(&room_type)
            || (room_type == "RECYCLE" && !recycle_cost_projection)
        {
            continue;
        }
        let members: Vec<i64> = state
            .get(&["building", "roomSlots", slot_id.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_i64())
                    .filter(|id| *id > 0)
                    .collect()
            })
            .unwrap_or_default();
        out.push((slot_id, room_type, members));
    }
    out
}

/// 按已解析好的激活技能写入 `apCost.self`（热路径入口：复用 recompute 的 `active`）。
fn allows_long_order_cost(
    state: &mut PlayerState,
    slot: &str,
    room: &str,
    scoped: bool,
) -> bool {
    !scoped || room != "TRADING" || crate::trading::long_order_mood_applies(state, slot)
}

fn write_room_ap_cost(
    state: &mut PlayerState,
    slots: &[(String, String, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
) -> Result<usize, RuleError> {
    let mut changed = 0;
    let scoped_manufacture = package.filter(|_| crate::building_skills::skill_data_fixes_enabled(state));
    let scoped_trade_mood = crate::trading::long_order_mood_enabled(state);
    let self_cost_elimination_fix = manufacture_self_cost_elimination_fix_enabled(state);
    for (slot_id, room_type, members) in slots {
        let long_cost = allows_long_order_cost(state, slot_id, room_type, scoped_trade_mood);
        let suppress_self_cost = self_cost_elimination_fix
            && room_type == "MANUFACTURE"
            && members
                .iter()
                .filter_map(|inst| active.get(inst))
                .flatten()
                .any(|buff| buff.buff_id.starts_with("manu_cost_all"));
        let formula = scoped_manufacture.filter(|_| room_type == "MANUFACTURE").map(|package| {
            state.get_str(&["building", "rooms", room_type, slot_id, "formulaId"])
                .and_then(|id| crate::room_speed::formula_buff_type(package, &id))
        });
        let mut target: HashMap<i64, i64> = HashMap::new();
        for inst in members.iter().copied() {
            let Some(buffs) = active.get(&inst) else {
                continue;
            };
            let points = if suppress_self_cost {
                0.0
            } else {
                skill_mood_cost(buffs.iter().filter(|buff| {
                    (long_cost || buff_group_key(&buff.buff_id) != "trade_ord_long")
                        && formula.as_ref().is_none_or(|kind| {
                            crate::room_speed::buff_targets_match(&buff.targets, kind.as_deref())
                        })
                }))
            };
            if points != 0.0 {
                target.insert(inst, -points_to_scale(points));
            }
        }
        let existing = state
            .object_keys(&[
                "building",
                "rooms",
                room_type.as_str(),
                slot_id.as_str(),
                "buff",
                "apCost",
                "self",
            ])
            .unwrap_or_default();
        for key in existing {
            let Ok(inst) = key.parse::<i64>() else {
                continue;
            };
            if target.contains_key(&inst) {
                continue;
            }
            changed += write_i64_count(
                state,
                &[
                    "building",
                    "rooms",
                    room_type.as_str(),
                    slot_id.as_str(),
                    "buff",
                    "apCost",
                    "self",
                    key.as_str(),
                ],
                0,
            )?;
        }
        for (inst, value) in target {
            let key = inst.to_string();
            changed += write_i64_count(
                state,
                &[
                    "building",
                    "rooms",
                    room_type.as_str(),
                    slot_id.as_str(),
                    "buff",
                    "apCost",
                    "self",
                    key.as_str(),
                ],
                value,
            )?;
        }
    }
    Ok(changed)
}

/// 独立入口（测试/工具）：自己解析在岗干员的激活技能后重算房间心情消耗修正。
pub fn apply_room_ap_cost_projection(
    state: &mut PlayerState,
    package: &Package,
) -> Result<usize, RuleError> {
    let slots = cost_room_slots(state);
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    for (_, room_type, members) in slots.iter() {
        for inst in members.iter().copied() {
            if active.contains_key(&inst) {
                continue;
            }
            let key = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
                continue;
            };
            let level = state
                .get_i64(&["troop", "chars", key.as_str(), "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
                .unwrap_or(0);
            let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
            let buffs = active_buffs_with_slot_selection(
                package,
                &char_id,
                level,
                phase,
                room_type,
                ap <= 0.0,
                highest_per_slot,
            );
            active.insert(inst, buffs);
        }
    }
    write_room_ap_cost(state, &slots, &active, Some(package))
}

/// 单独重算控制中枢线格式投影（测试/工具入口；`recompute_char_scales` 内部走同一路径）。
///
/// 只读算投影需要的成员事实，不重算 changeScale。
pub fn recompute_control_projection(
    state: &mut PlayerState,
    package: &Package,
) -> Result<ControlProjection, RuleError> {
    let Some(slot_keys) = state.object_keys(&["building", "roomSlots"]) else {
        return Ok(ControlProjection::default());
    };
    let mut control_slot: Option<(String, Vec<i64>)> = None;
    let mut occupancy = RoomOccupancy {
        faction_roster: control_faction_roster_enabled(state),
        ..RoomOccupancy::default()
    };
    let mut room_slots: Vec<(String, String, i64, Vec<i64>)> = Vec::new();
    for slot_id in slot_keys {
        let room_type = state
            .get_str(&["building", "roomSlots", slot_id.as_str(), "roomId"])
            .unwrap_or_default();
        let level = state
            .get_i64(&["building", "roomSlots", slot_id.as_str(), "level"])
            .unwrap_or(1);
        let members: Vec<i64> = state
            .get(&["building", "roomSlots", slot_id.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_i64())
                    .filter(|id| *id > 0)
                    .collect()
            })
            .unwrap_or_default();
        let mut chars = Vec::with_capacity(members.len());
        for inst in members.iter().copied() {
            let key = inst.to_string();
            if let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) {
                chars.push(char_id);
            }
        }
        if room_type == "CONTROL" && control_slot.is_none() {
            control_slot = Some((slot_id.clone(), members.clone()));
        }
        if room_type == "TRAINING"
            && training_specialization_active(state, &slot_id, &members)
        {
            occupancy.training_specialization = true;
        }
        room_slots.push((slot_id, room_type.clone(), level, members));
        occupancy.slots.push((room_type, chars));
    }
    let Some((slot_id, members)) = control_slot else {
        return Ok(ControlProjection::default());
    };
    let mut facts: Vec<(i64, String)> = Vec::new();
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    let mut dorm_best: HashMap<String, f64> = HashMap::new();
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    for inst in members {
        let key = inst.to_string();
        let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
            continue;
        };
        let level = state
            .get_i64(&["troop", "chars", key.as_str(), "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
            .unwrap_or(0);
        let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
        let buffs = active_buffs_with_slot_selection(
            package,
            &char_id,
            level,
            phase,
            "CONTROL",
            ap <= 0.0,
            highest_per_slot,
        );
        for buff in &buffs {
            if let Some(points) = parse_control_dorm_points(&buff.description) {
                let group = buff_group_key(&buff.buff_id).to_string();
                let entry = dorm_best.entry(group).or_insert(f64::MIN);
                if points > *entry {
                    *entry = points;
                }
            }
        }
        active.insert(inst, buffs);
        facts.push((inst, char_id));
    }
    let dorm_global: f64 = dorm_best.values().copied().filter(|v| *v > f64::MIN).sum();
    let resource_pool = crate::resource_points::resource_pool_from_active(
        state,
        &room_slots,
        &active,
        Some(package),
    )?;
    let control_training_scope = highest_per_slot && control_training_scope_enabled(state);
    let activity_room_exclusion =
        crate::building_skills::activity_room_exclusion_enabled(state);
    let control_static_skill_scope = control_static_skill_scope_enabled(state);
    let projection = control_projection_from_active(
        &facts,
        &active,
        package,
        dorm_global,
        &occupancy,
        control_training_scope,
        activity_room_exclusion,
        control_static_skill_scope,
        &resource_pool,
        highest_per_slot,
        control_expansion_enabled(state),
        control_faction_mood_enabled(state),
        control_trade_threshold_enabled(state),
    );
    write_control_projection(state, slot_id.as_str(), &projection)?;
    Ok(projection)
}

/// 旧 WAL 的「患难之交」：按座位顺序互换心情。
///
/// 从列表第 2 个位置起逐个检查，若该位置干员持有 `dorm_exchangeAp*` 技能且自身心情为满
/// （`ap >= 8640000`，缺失按满心情处理），就与前一位（`charInstIds[i-1]`）互换 `ap`；
/// 任一方为空位 `<= 0` 则跳过。由 `assignChar` 在换班后、重算心情档位前调用。
///
/// 返回互换次数（0 表示无变化）。
pub fn apply_dorm_mood_exchange(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
) -> Result<usize, RuleError> {
    let Some(package) = package else {
        return Ok(0);
    };
    let ids: Vec<i64> = state
        .get(&["building", "roomSlots", room_slot_id, "charInstIds"])
        .and_then(|value| value.as_array().cloned())
        .map(|ids| ids.iter().filter_map(|id| id.as_i64()).collect())
        .unwrap_or_default();
    if ids.len() < 2 {
        return Ok(0);
    }
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    let mut swaps = 0usize;
    for i in 1..ids.len() {
        swaps += usize::from(exchange_dorm_pair(
            state, package, ids[i], ids[i - 1], highest_per_slot,
        )?);
    }
    Ok(swaps)
}

pub(crate) fn exchange_dorm_pair(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
    prev: i64,
    highest_per_slot: bool,
) -> Result<bool, RuleError> {
    if inst <= 0 || prev <= 0 {
        return Ok(false);
    }
    let key = inst.to_string();
    let my_ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
    if my_ap < MAX_AP as f64 {
        return Ok(false);
    }
    let Some(char_id) = state.get_str(&["troop", "chars", &key, "charId"]) else {
        return Ok(false);
    };
    let level = state.get_i64(&["troop", "chars", &key, "level"]).unwrap_or(1);
    let phase = state.get_i64(&["troop", "chars", &key, "evolvePhase"]).unwrap_or(0);
    let active = active_buffs_with_slot_selection(
        package, &char_id, level, phase, "DORMITORY", false, highest_per_slot,
    );
    if !active
        .iter()
        .any(|buff| buff.buff_id.starts_with("dorm_exchangeAp"))
    {
        return Ok(false);
    }
    let prev_key = prev.to_string();
    let prev_ap = read_building_ap(state, &prev_key).unwrap_or(MAX_AP as f64);
    let ap_path = ["building", "chars", &key, "ap"];
    let prev_path = ["building", "chars", &prev_key, "ap"];
    if building_ap_fix_enabled(state) {
        state.set_f64(&ap_path, prev_ap)?;
        state.set_f64(&prev_path, my_ap)?;
    } else {
        state.set_i64(&ap_path, prev_ap as i64)?;
        state.set_i64(&prev_path, my_ap as i64)?;
    }
    Ok(true)
}
