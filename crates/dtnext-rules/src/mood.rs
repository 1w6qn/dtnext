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
//! - 宿舍技能作用域（all/self/single/shared 分发）尚未实现，只保留
//!   结构基础 (1.5 + 0.1×等级 + 氛围×0.0004) 与控制中枢宿舍全局加成。
//! - 控制中枢「心情每小时恢复」类技能与「其他设施恢复」尚未实现。
//! - 加工站配方级心情修正（apCost 通道）尚未实现。
use std::collections::HashMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::RuleError;

/// 心情上限（raw AP）。
pub const MAX_AP: i64 = 8_640_000;
/// 工作房基础心情消耗（raw AP/秒，见模块文档的实测口径）。
pub const WORK_BASE_SCALE: i64 = -65;
/// 宿舍基础恢复的结构项（点/小时）：1.5 + 0.1×等级 + 氛围×0.0004。
pub const DORM_BASE_POINTS: f64 = 1.5;
pub const DORM_PER_LEVEL_POINTS: f64 = 0.1;
pub const DORM_PER_COMFORT_POINTS: f64 = 0.0004;

const BUILDING_TABLE: &str = "building_data";
const CHARS_CONTAINER: &str = "Chars";
const BUFFS_CONTAINER: &str = "Buffs";

/// 重算结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoodOutcome {
    /// 档位发生变化的干员数。
    pub changed: usize,
    /// 参与计算的干员数（building.chars 中的条目数）。
    pub considered: usize,
}

/// 一条激活的基建技能（buff 行 + 已满足的门槛）。
#[derive(Debug, Clone)]
pub struct ActiveBuff {
    pub buff_id: String,
    pub description: String,
    /// 房间类型位标志（缺失 = 不限房间）。
    pub room_type: Option<i64>,
    pub cond_level: i64,
    pub cond_phase: i64,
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

/// 干员在指定房间类型下激活的技能行（门槛 + 房间类型过滤）。
pub fn active_buffs(
    package: &Package,
    char_id: &str,
    level: i64,
    evolve_phase: i64,
    room_type: &str,
    dispersed: bool,
) -> Vec<ActiveBuff> {
    let mut out = Vec::new();
    if dispersed {
        return out;
    }
    let Some(rec) = package.record(BUILDING_TABLE, CHARS_CONTAINER, char_id) else {
        return out;
    };
    let Some(slots) = rec.list("BuffChar") else { return out };
    for i in 0..slots.len() {
        let Some(slot) = slots.table(i) else { continue };
        let Some(data) = slot.list("BuffData") else { continue };
        for j in 0..data.len() {
            let Some(item) = data.table(j) else { continue };
            let Some(buff_id) = item.str("BuffId") else { continue };
            let cond = item.table("Cond");
            let (cond_level, cond_phase) = match cond {
                Some(c) => (c.i64("Level").unwrap_or(0), c.i64("Phase").unwrap_or(0)),
                None => (0, 0),
            };
            if level < cond_level || evolve_phase < cond_phase {
                continue;
            }
            let Some(buff) = package.record(BUILDING_TABLE, BUFFS_CONTAINER, buff_id) else {
                continue;
            };
            let buff_room = buff_room_type(&buff);
            if let Some(flags) = buff_room {
                if !room_type_matches(flags, room_type) {
                    continue;
                }
            }
            out.push(ActiveBuff {
                buff_id: buff_id.to_string(),
                description: buff.str("Description").unwrap_or_default().to_string(),
                room_type: buff_room,
                cond_level,
                cond_phase,
            });
        }
    }
    out
}

/// buff 行的房间类型（位标志；字符串形态的旧表也兼容）。
fn buff_room_type(rec: &dtnext_data::Record<'_>) -> Option<i64> {
    if let Some(flags) = rec.i64("RoomType") {
        return Some(flags);
    }
    rec.str("RoomType").and_then(room_flag_of)
}

/// 房间类型位标志匹配：任意位命中即适用。
fn room_type_matches(flags: i64, room_type: &str) -> bool {
    if flags <= 0 {
        return true;
    }
    let Some(flag) = room_flag_of(room_type) else {
        return false;
    };
    flags == flag || (flags & flag) != 0
}

/// 房间类型名 → 位标志。
pub fn room_flag_of(room_type: &str) -> Option<i64> {
    let table = [
        (1_i64, "CONTROL"),
        (2, "POWER"),
        (4, "MANUFACTURE"),
        (8, "SHOP"),
        (16, "DORMITORY"),
        (32, "MEETING"),
        (64, "HIRE"),
        (128, "ELEVATOR"),
        (256, "CORRIDOR"),
        (512, "TRADING"),
        (1024, "WORKSHOP"),
        (2048, "TRAINING"),
        (4096, "PRIVATE"),
        (8192, "RECYCLE"),
    ];
    table.iter().find(|(_, name)| *name == room_type).map(|(f, _)| *f)
}

/// 房间类型归一化：官方表混用字符串（"MANUFACTURE"）与位标志数值（4）。
pub fn normalize_room_type(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(flag) = trimmed.parse::<i64>() {
        return room_type_of_flag(flag).unwrap_or_default().to_string();
    }
    trimmed.to_ascii_uppercase()
}

fn room_type_of_flag(flag: i64) -> Option<&'static str> {
    let table = [
        (1_i64, "CONTROL"),
        (2, "POWER"),
        (4, "MANUFACTURE"),
        (8, "SHOP"),
        (16, "DORMITORY"),
        (32, "MEETING"),
        (64, "HIRE"),
        (128, "ELEVATOR"),
        (256, "CORRIDOR"),
        (512, "TRADING"),
        (1024, "WORKSHOP"),
        (2048, "TRAINING"),
        (4096, "PRIVATE"),
        (8192, "RECYCLE"),
    ];
    table.iter().find(|(f, _)| *f == flag).map(|(_, name)| *name)
}

/// buff 组键：去掉 \`[000]\` 之类的档位后缀，同组内只取最高档。
pub fn buff_group_key(buff_id: &str) -> &str {
    match buff_id.find('[') {
        Some(idx) => &buff_id[..idx],
        None => buff_id,
    }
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
    let tag_len = if kind == "vup" { "<@cc.vup>".len() } else { "<@cc.vdown>".len() };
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
/// - 控制中枢/训练室/其他 → 0（控制中枢技能恢复尚未实现）。
///
/// `package` 为空时跳过（没有技能数据只算基础项会把技能修正抹平成错误值）。
///
/// 热路径注意：本函数在每次换班类请求后调用，因此只做路径级读取（不克隆
/// building.chars / troop.chars 整棵子树），在岗干员的技能行也只解析一次。
pub fn recompute_char_scales(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<MoodOutcome, RuleError> {
    let Some(package) = package else {
        return Ok(MoodOutcome::default());
    };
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
            .map(|ids| ids.iter().filter_map(|id| id.as_i64()).filter(|id| *id > 0).collect())
            .unwrap_or_default();
        let index = slots.len();
        for inst in members.iter().copied() {
            assigned.insert(inst, index);
        }
        slots.push((slot_id, SlotInfo { room_type, level, members }));
    }

    // 在岗干员事实 + 其房间类型下激活的技能行（每人一次）。
    let mut facts: HashMap<i64, (i64, i64, bool)> = HashMap::new();
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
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
        let ap = state
            .get_i64(&["building", "chars", key.as_str(), "ap"])
            .unwrap_or(MAX_AP);
        let dispersed = ap <= 0;
        active.insert(
            inst,
            active_buffs(package, &char_id, level, phase, &room_type, dispersed),
        );
        facts.insert(inst, (level, phase, dispersed));
    }

    // 控制中枢 → 宿舍全局加成（同组取最高档）。
    let mut control_best: HashMap<String, f64> = HashMap::new();
    for (inst, buffs) in active.iter() {
        if slots[assigned[inst]].1.room_type != "CONTROL" {
            continue;
        }
        for buff in buffs {
            if let Some(points) = parse_control_dorm_points(&buff.description) {
                let key = buff_group_key(&buff.buff_id).to_string();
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

    // 房间级修正：所有/全体干员心情消耗减免、消除心情消耗。
    let mut room_relief = vec![0.0_f64; slots.len()];
    let mut room_eliminate = vec![false; slots.len()];
    for (index, (_, info)) in slots.iter().enumerate() {
        for inst in info.members.iter().copied() {
            let Some(buffs) = active.get(&inst) else { continue };
            for buff in buffs {
                if parse_mood_eliminate(&buff.description) {
                    room_eliminate[index] = true;
                }
                if let Some(points) = parse_room_wide_relief_points(&buff.description) {
                    room_relief[index] = room_relief[index].max(points);
                }
            }
        }
    }

    let Some(char_keys) = state.object_keys(&["building", "chars"]) else {
        return Ok(MoodOutcome::default());
    };
    let mut changed = 0_usize;
    let mut considered = 0_usize;
    for key in char_keys {
        let Ok(inst) = key.parse::<i64>() else { continue };
        considered += 1;
        let scale = match assigned.get(&inst) {
            None => 0,
            Some(index) => {
                let (slot_id, info) = &slots[*index];
                match info.room_type.as_str() {
                    "DORMITORY" => {
                        let comfort = state
                            .get_f64(&["building", "rooms", "DORMITORY", slot_id.as_str(), "comfort"])
                            .unwrap_or(0.0);
                        points_to_scale(
                            DORM_BASE_POINTS
                                + DORM_PER_LEVEL_POINTS * info.level as f64
                                + DORM_PER_COMFORT_POINTS * comfort
                                + dorm_global,
                        )
                    }
                    room_type if work_consumes(room_type) => {
                        if room_eliminate[*index] {
                            0
                        } else {
                            let mut scale = WORK_BASE_SCALE;
                            if room_type == "MANUFACTURE" || room_type == "TRADING" {
                                scale += headcount_relief(info.members.len());
                            }
                            scale += points_to_scale(room_relief[*index]);
                            if let Some(buffs) = active.get(&inst) {
                                scale -= points_to_scale(skill_mood_cost(buffs));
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
    Ok(MoodOutcome { changed, considered })
}

/// 同组取已解锁最高档的心情消耗（点/小时，正数 = 消耗增加）。
fn skill_mood_cost(active: &[ActiveBuff]) -> f64 {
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
