//! 会客室与线索：线索盒/每日线索/收发/留言板/信用点（M2 第三十八切片）。
//!
//! 语义对齐参考实现 DoctorateTs app/game/modules/building/logic/meeting.ts：
//! - 会客室（MEETING）首个槽位的 ownStock（自有线索）/ receiveStock（好友赠送）/ board
//!   （留言板，{[阵营]: clueId}）/ dailyReward（当日线索）/ socialReward（信用点）/
//!   clueReceiveCount（当日接收计次）/ infoShare（情报分享会话）。
//! - 线索对象对齐官方存档：{id, type, number, uid, name, nickNum, chars, inUse, ts}；
//!   自有/接收线索都带绝对过期时间戳 ts（now + expiredDays×86400），过期即从库存移除；
//!   上板线索保留在 ownStock 里、以 inUse=1 标记（官方模型，不是移动）。
//! - 会客室线索速度计入「每个额外招募位 +5%」（办公室等级；不含初始位），汇总人力办公室的
//!   `hire_spd&clue` 全局加成，并读取中枢 `buff.meeting.speedUp`。
//! - 信用经济（clue_data 常数）：产出线索 +20（outputBasicBonus）、转赠 +20（transferBonus）、
//!   回收自有线索 +5（recycleBonus）、接收好友线索第 1/2/3 张 +15/10/5（receiveTimeBonus）。
//! - 红点：pushFlags.hasClues = 存在 inUse=0 的线索。
//!
//! 与参考实现的已知差异：
//! - 定时线索在新版时钟启用技能倾向，旧记录和每日线索仍使用均匀权重；随机来源可重放。
//! - 历史 send_clue/send_clue_auto 保留自环语义供旧 WAL 重放；跨玩家发送使用独立的
//!   prepare_clue_gift/accept_clue_gift，投递与跨玩家提交由外层协调。
//! - getMeetingroomReward 按参考实现一次性发放 socialReward{daily+search} 并清零。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};
use crate::building_skills::{active_buffs_with_slot_selection, ActiveBuff};
use crate::mood::{read_building_ap, MAX_AP, MOOD_AP_PER_POINT};
use crate::workshop_synth::load_char_names;
use crate::RuleError;

pub(crate) mod tendency;
pub use tendency::{
    enable as enable_tendency, enable_scope as enable_tendency_scope, enabled as tendency_enabled,
    scope_enabled as tendency_scope_enabled,
};

/// clue_data 表名与根记录类名。
pub const CLUE_TABLE: &str = "clue_data";
const CLUE_ROOT_CLASS: &str = "clz_Torappu_MeetingClueData";

/// 缺表/缺字段时的官方缺省值（与 clue_data.json 实测一致）。
const DEFAULT_INVENTORY_LIMIT: i64 = 10;
const DEFAULT_OUTPUT_BASIC_BONUS: i64 = 20;
const DEFAULT_TRANSFER_BONUS: i64 = 20;
const DEFAULT_RECYCLE_BONUS: i64 = 5;
const DEFAULT_EXPIRED_DAYS: i64 = 10;
/// 缺表时的阵营清单（clue_data.ClueTypes 实测 7 个）。
const DEFAULT_FACTIONS: [&str; 7] = [
    "RHINE",
    "PENGUIN",
    "BLACKSTEEL",
    "URSUS",
    "GLASGOW",
    "KJERAG",
    "RHODES",
];
/// 接收好友线索第 1/2/3 张的信用（receiveTimeBonus 实测 15/10/5）。
const DEFAULT_RECEIVE_BONUS: [i64; 3] = [15, 10, 5];

/// 会客室相关常数（从内容包读，逐项回退官方缺省值）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClueConstants {
    /// 自有线索库上限（clue_data.InventoryLimit，实测 10）。
    pub inventory_limit: i64,
    /// 每产出 1 张线索的信用（outputBasicBonus）。
    pub output_basic_bonus: i64,
    /// 转赠 1 张线索的信用（transferBonus）。
    pub transfer_bonus: i64,
    /// 回收 1 张自有线索的信用（recycleBonus）。
    pub recycle_bonus: i64,
    /// 线索过期天数（expiredDays）。
    pub expired_days: i64,
    /// 阵营清单（clue_data.ClueTypes 顺序）。
    pub factions: Vec<String>,
}

impl Default for ClueConstants {
    fn default() -> Self {
        Self {
            inventory_limit: DEFAULT_INVENTORY_LIMIT,
            output_basic_bonus: DEFAULT_OUTPUT_BASIC_BONUS,
            transfer_bonus: DEFAULT_TRANSFER_BONUS,
            recycle_bonus: DEFAULT_RECYCLE_BONUS,
            expired_days: DEFAULT_EXPIRED_DAYS,
            factions: DEFAULT_FACTIONS.iter().map(|f| f.to_string()).collect(),
        }
    }
}

impl ClueConstants {
    /// 线索过期秒数（expiredDays × 86400）。
    pub fn expiry_seconds(&self) -> i64 {
        self.expired_days.max(1) * 86_400
    }

    /// 本日接收第 n 张好友线索的信用（n 从 1 起；第 4 张起 0）。
    pub fn receive_bonus(&self, nth: i64) -> i64 {
        if nth <= 0 || nth as usize > DEFAULT_RECEIVE_BONUS.len() {
            return 0;
        }
        DEFAULT_RECEIVE_BONUS[(nth - 1) as usize]
    }
}

/// 从内容包读会客室常数（缺表/缺字段逐项回退官方缺省值）。
pub fn load_clue_constants(package: &Package) -> ClueConstants {
    let mut out = ClueConstants::default();
    let Some(root) = package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS) else {
        return out;
    };
    if let Some(v) = root.i64("InventoryLimit").filter(|v| *v > 0) {
        out.inventory_limit = v;
    }
    if let Some(v) = root.i64("OutputBasicBonus").filter(|v| *v >= 0) {
        out.output_basic_bonus = v;
    }
    if let Some(v) = root.i64("TransferBonus").filter(|v| *v >= 0) {
        out.transfer_bonus = v;
    }
    if let Some(v) = root.i64("RecycleBonus").filter(|v| *v >= 0) {
        out.recycle_bonus = v;
    }
    if let Some(v) = root.i64("ExpiredDays").filter(|v| *v > 0) {
        out.expired_days = v;
    }
    if let Some(types) = root.list("ClueTypes") {
        let mut factions = Vec::with_capacity(types.len());
        for i in 0..types.len() {
            if let Some(ty) = types.table(i).and_then(|row| row.str("ClueType")) {
                factions.push(ty.to_string());
            }
        }
        if !factions.is_empty() {
            out.factions = factions;
        }
    }
    out
}

/// 会客室库存字段（比较后只写真正变化的字段，delta 保持叶子级）。
const ROOM_FIELDS: [&str; 11] = [
    "ownStock",
    "receiveStock",
    "board",
    "dailyReward",
    "socialReward",
    "infoShare",
    "expiredReward",
    "received",
    "speed",
    "processPoint",
    "lastUpdateTime",
];

/// 读取会客室首个槽位：(slotId, room 对象克隆)。
fn load_meeting(state: &mut PlayerState) -> Option<(String, Value)> {
    let rooms = state.get(&["building", "rooms", "MEETING"])?;
    let map = rooms.as_object()?;
    let (slot_id, room) = map.iter().next()?;
    Some((slot_id.clone(), room.clone()))
}

/// 写会客室槽位的单个字段（叶子路径，delta 只带这个字段）。
fn store_room(
    state: &mut PlayerState,
    slot_id: &str,
    field: &str,
    value: Value,
) -> Result<(), RuleError> {
    state.set_value(&["building", "rooms", "MEETING", slot_id, field], value)?;
    Ok(())
}

/// 把改动过的会客室字段落库（只写与旧值不同的字段）。
fn commit_room(
    state: &mut PlayerState,
    slot_id: &str,
    old: &Value,
    new: &Value,
) -> Result<(), RuleError> {
    for field in ROOM_FIELDS {
        let before = old.get(field).cloned().unwrap_or(Value::Null);
        let after = new.get(field).cloned().unwrap_or(Value::Null);
        if before == after {
            continue;
        }
        if field == "board" {
            if let Some(entries) = before.as_object() {
                for key in entries.keys().filter(|key| after.get(key.as_str()).is_none()) {
                    state.remove_value_with_delta(&[
                        "building", "rooms", "MEETING", slot_id, "board", key,
                    ])?;
                }
            }
        }
        store_room(state, slot_id, field, after)?;
    }
    Ok(())
}

/// 会客室红点：存在未上板（inUse=0）线索时为 1，否则 0。
fn refresh_clue_flag(state: &mut PlayerState, room: &Value) -> Result<(), RuleError> {
    let mut pending = false;
    for key in ["ownStock", "receiveStock"] {
        if let Some(list) = room.get(key).and_then(Value::as_array) {
            for clue in list {
                if clue.get("inUse").and_then(Value::as_i64).unwrap_or(0) == 0 {
                    pending = true;
                }
            }
        }
    }
    let target = i64::from(pending);
    if state.get_i64(&["pushFlags", "hasClues"]) != Some(target) {
        if state.get(&["pushFlags"]).is_none() {
            state.set_value(&["pushFlags"], json!({ "hasClues": target }))?;
        } else {
            state.set_i64(&["pushFlags", "hasClues"], target)?;
        }
    }
    Ok(())
}

/// 加社交点（信用）。
fn add_social_point(state: &mut PlayerState, amount: i64) -> Result<i64, RuleError> {
    if amount == 0 {
        return Ok(state.get_i64(&["status", "socialPoint"]).unwrap_or(0));
    }
    let current = state.get_i64(&["status", "socialPoint"]).unwrap_or(0);
    let next = current.saturating_add(amount);
    state.wallet_set(dtnext_state::WalletCurrency::SocialPoint, next)?;
    Ok(next)
}

/// 会客室是否有进驻干员（空会客室不发放每日线索）。
fn meeting_staffed(state: &mut PlayerState) -> bool {
    let Some(slots) = state.get(&["building", "roomSlots"]) else {
        return false;
    };
    let Some(map) = slots.as_object() else {
        return false;
    };
    map.values().any(|slot| {
        slot.get("roomId").and_then(Value::as_str) == Some("MEETING")
            && slot
                .get("charInstIds")
                .and_then(Value::as_array)
                .map(|list| !list.is_empty())
                .unwrap_or(false)
    })
}

/// 确定性伪随机数（splitmix64）：同 uid/时刻/库存 → 同一张线索（WAL 重放逐字一致）。
fn roll(uid: &str, now: i64, salt: u64) -> f64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    for byte in uid.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    let mut x = hash
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((now as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
        .wrapping_add(salt.wrapping_mul(0x94D0_49BB_1331_11EB));
    crate::random::next_f64(&mut x)
}

/// 按阵营清单均匀抽一个派系（确定性）。
fn pick_faction(constants: &ClueConstants, uid: &str, now: i64, salt: u64) -> String {
    let factions = &constants.factions;
    if factions.is_empty() {
        return "RHINE".to_string();
    }
    let index = ((roll(uid, now, salt) * factions.len() as f64) as usize)
        .min(factions.len().saturating_sub(1));
    factions[index].clone()
}

/// 会客室线索搜集速度（官服口径，PRTS 罗德岛基建/会客室）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeetingSpeed {
    /// 有效搜集速度（point/秒；100% 基准 = 100）。
    pub speed: i64,
    /// 总倍率 = 设施等级基础效率 + 宿舍氛围档 + Σ在岗干员 + 后勤技能 + 交流加成。
    pub multiplier: f64,
    /// 后勤技能（含线索交流）百分比加成合计。
    pub skill_bonus: f64,
}

/// 每份线索的基准时长（秒）：20 小时 @100% 速度（PRTS 会客室页）。
pub const CLUE_BASE_SECONDS: i64 = 72_000;

/// 会客室等级基础效率（107% / 109% / 111%，PRTS 会客室页）。
pub const MEETING_PHASE_EFFICIENCY: [f64; 3] = [1.07, 1.09, 1.11];

/// 每日线索边界标记（dnExt.clue.day，UTC+8 本地日序号）。
const DAILY_CLUE_DAY: [&str; 2] = ["clue", "day"];
const GUARANTEE_ENABLED_AT: &[&str] = &["clue", "guaranteeEnabledAt"];
const ELAPSED_IDLE: &[&str] = &["clue", "elapsedIdleSince"];

pub fn guarantee_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, GUARANTEE_ENABLED_AT).is_some()
}

/// 只由新版 tick 启用；重复调用不移动起算时间。
pub fn enable_guarantee(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !guarantee_enabled(state) {
        ext_set_i64(state, GUARANTEE_ENABLED_AT, now)?;
    }
    Ok(())
}

pub fn elapsed_idle_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, ELAPSED_IDLE).is_some()
}

pub fn enable_elapsed_idle(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, ELAPSED_IDLE, now)?;
    Ok(())
}

/// 每日线索产出结果（供基建 tick 统计）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeetingAccrual {
    /// 本轮真实入库的线索数。
    pub clues: usize,
    /// 本轮发放的信用合计。
    pub social_point: i64,
    /// 当前有效搜集速度。
    pub speed: i64,
    /// 是否写入了状态（进度/线索/信用/日边界）。
    pub changed: bool,
}

/// UTC+8 本地日序号。
fn local_day(now: i64) -> i64 {
    now.saturating_add(crate::reset::GAME_RESET_UTC_OFFSET_SECONDS)
        .div_euclid(86_400)
}

/// 干员稀有度索引（character_table.Rarity 枚举：TIER_1 = 0 … TIER_6 = 5）。
fn char_rarity_index(package: &Package, char_id: &str) -> i64 {
    package
        .record("character_table", "Characters", char_id)
        .and_then(|record| record.i64("Rarity"))
        .unwrap_or(0)
}

/// 宿舍总氛围 → 线索速度档（≥2000 +5%、≥3000 +10%、≥4000 +15%）。
fn comfort_clue_bonus(total_comfort: i64) -> f64 {
    if total_comfort >= 4_000 {
        0.15
    } else if total_comfort >= 3_000 {
        0.10
    } else if total_comfort >= 2_000 {
        0.05
    } else {
        0.0
    }
}

/// 单个在岗干员的线索速度加成（稀有度 2/4/5% + 精英阶段 8/16% + 非涣散 5%）。
fn char_clue_bonus(rarity_index: i64, evolve_phase: i64, dispersed: bool) -> f64 {
    let mut bonus = if rarity_index >= 5 {
        0.05
    } else if rarity_index == 4 {
        0.04
    } else if rarity_index == 3 {
        0.02
    } else {
        0.0
    };
    if evolve_phase >= 2 {
        bonus += 0.16;
    } else if evolve_phase == 1 {
        bonus += 0.08;
    }
    if !dispersed {
        bonus += 0.05;
    }
    bonus
}

/// 描述里的百分比数值（线索搜集速度提升<@cc.vup>25%</> → 0.25 列表）。
fn percent_values(text: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut buffer = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() || (ch == '.' && !buffer.is_empty()) {
            buffer.push(ch);
        } else if ch == '%' {
            if let Ok(value) = buffer.parse::<f64>() {
                out.push(value / 100.0);
            }
            buffer.clear();
        } else {
            buffer.clear();
        }
    }
    out
}

/// 技能族键（去掉尾部的 [NNN] 档位后缀，同种效果取最高时按族分组）。
fn buff_family(buff_id: &str) -> &str {
    match buff_id.find('[') {
        Some(index) => &buff_id[..index],
        None => buff_id,
    }
}

/// 具名同房速度条件：返回条件前的基础描述、同伴名字和追加比例。
fn named_roommate_speed(description: &str) -> Option<(&str, &str, f64)> {
    let (base, tail) = description.split_once("当与")?;
    let (partner, effect) = tail.split_once("一起工作时")?;
    let partner = partner.trim();
    let name = partner.strip_suffix("进驻会客室").unwrap_or(partner).trim();
    let name = name.strip_suffix("干员").unwrap_or(name).trim();
    let name = if let Some(tagged) = name.strip_prefix("<@cc.kw>") {
        tagged.strip_suffix("</>")?.trim()
    } else {
        name
    };
    if name.is_empty() || name.contains(['<', '>', '，', ',', '；', ';', '。']) {
        return None;
    }
    // 旧描述也可用纯文本名字，并沿用上文的速度主语而只写「额外提升」。
    let effect = effect.trim_start_matches(|ch: char| ch.is_whitespace() || "，,：:".contains(ch));
    let extra = effect
        .strip_prefix("线索搜集速度额外提升")
        .or_else(|| effect.strip_prefix("额外提升"))?
        .split(['，', ',', '；', ';', '。'])
        .next()?;
    Some((base, name, percent_values(extra).into_iter().next()?))
}

/// 会客室速度中的具名控制中枢条件（当前包为「若 X 进驻控制中枢」）。
fn named_control_room_condition(description: &str) -> Option<&str> {
    let tagged = description.split_once("若")?.1.strip_prefix("<@cc.kw>")?;
    let (name, suffix) = tagged.split_once("</>")?;
    suffix
        .trim_start()
        .starts_with("进驻控制中枢")
        .then_some(name)
}

/// 读取指定房间已进驻干员的 charId。
fn room_char_ids(state: &mut PlayerState, room_type: &str) -> Vec<String> {
    let Some(slots) = state.object_keys(&["building", "roomSlots"]) else {
        return Vec::new();
    };
    let mut char_ids = Vec::new();
    for slot_id in slots {
        if state
            .get_str(&["building", "roomSlots", slot_id.as_str(), "roomId"])
            .as_deref()
            != Some(room_type)
        {
            continue;
        }
        let insts = state
            .get(&["building", "roomSlots", slot_id.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        for inst in insts.iter().filter_map(Value::as_i64).filter(|id| *id > 0) {
            let key = inst.to_string();
            if let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) {
                char_ids.push(char_id);
            }
        }
    }
    char_ids.sort_unstable();
    char_ids.dedup();
    char_ids
}

/// 会客室后勤技能的线索搜集速度加成（同族取最高后求和）。
///
/// - meet_spd&exchange 族：仅在「处于线索交流」（交流板有线索）时生效；
/// - 描述含「只有自身处于工作状态」：房间只有 1 名干员时才生效；
/// - 描述含「与其他干员进驻会客室一起工作时」：房间至少 2 名干员时才生效；
/// - elapsed 接管后，「当与 X 一起工作时额外提升」仅按同房在岗干员叠加。
fn skill_speed_bonus(
    buffs: &[ActiveBuff],
    condition_members: i64,
    in_exchange: bool,
    extra_recruit_slots: i64,
    warmup: Option<i64>,
    control_condition_active: bool,
    mut has_working_roommate: impl FnMut(&str) -> bool,
    mut special_bonus: impl FnMut(&ActiveBuff) -> Option<f64>,
) -> f64 {
    let mut best: std::collections::BTreeMap<&str, f64> = std::collections::BTreeMap::new();
    for buff in buffs {
        let description = buff.description.as_str();
        if !description.contains("线索搜集速度") {
            continue;
        }
        let family = buff_family(&buff.buff_id);
        if let Some(value) = special_bonus(buff) {
            let best = best.entry(family).or_default();
            *best = best.max(value);
            continue;
        }
        if buff.buff_id.contains("exchange") && !in_exchange {
            continue;
        }
        // 条件只门控明示的速度效果；同一描述里的线索概率不在此处求值。
        if buff.buff_id.starts_with("meet_spd_notOwned_P")
            && warmup.is_some()
            && !control_condition_active
        {
            continue;
        }
        if description.contains("只有自身处于工作状态") && condition_members != 1 {
            continue;
        }
        if description.contains("与其他干员进驻会客室一起工作时") && condition_members < 2
        {
            continue;
        }
        // 无 marker 时仍解析原文，保留历史 WAL 的原有取值（包括纯条件档）。
        let named = if warmup.is_some() {
            named_roommate_speed(description)
        } else {
            None
        };
        let base = named.map_or(description, |(base, _, _)| base);
        let per_slot = base.contains("每个招募位");
        let value = base.find("线索搜集速度").and_then(|anchor| {
            if per_slot {
                // 该族写作「每个招募位 … +5% 线索搜集速度」，数值在锚点之前。
                percent_values(&base[..anchor])
                    .last()
                    .copied()
                    .or_else(|| percent_values(&base[anchor..]).into_iter().next())
            } else {
                percent_values(&base[anchor..]).into_iter().next()
            }
        });
        let ramped = warmup
            .filter(|_| buff.buff_id.starts_with("meet_spd_hast"))
            .and_then(|seconds| crate::room_speed::ramp_speed_value(description, seconds));
        let mut value = match (ramped.or(value), named) {
            (Some(base), _) => base,
            (None, Some(_)) => 0.0,
            (None, None) => continue,
        };
        if per_slot {
            // 不含初始招募位；办公室等级就是额外招募位数。
            value *= extra_recruit_slots.max(0) as f64;
        }
        if let Some((_, name, extra)) = named {
            if has_working_roommate(name) {
                value += extra;
            }
        }
        let entry = best.entry(family).or_insert(0.0);
        if value > *entry {
            *entry = value;
        }
    }
    best.values().sum()
}

fn meeting_special_speed(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
    members: &[i64],
    buff: &ActiveBuff,
    pool: &mut Option<HashMap<String, i64>>,
) -> Result<Option<f64>, RuleError> {
    let desc = buff.description.as_str();
    match buff_family(&buff.buff_id) {
        "meet_spd_bd" => {
            let Some(every) = desc.find('每') else {
                return Ok(None);
            };
            let base = percent_values(&desc[..every])
                .first()
                .copied()
                .unwrap_or(0.0);
            if pool.is_none() {
                *pool = Some(crate::resource_points::resource_pool_from_state(state, package)?);
            }
            let Some(pool) = pool.as_ref() else {
                return Ok(None);
            };
            let Some(extra) =
                crate::resource_points::resource_point_scaled_percent(&desc[every..], pool)
            else {
                return Ok(None);
            };
            Ok(Some(base + extra / 100.0))
        }
        "meet_spd&sami" => {
            let percents = percent_values(desc);
            let Some(base) = percents.first().copied() else {
                return Ok(None);
            };
            let has_partner = members
                .iter()
                .copied()
                .filter(|other| *other != inst)
                .any(|other| {
                    let key = other.to_string();
                    state
                        .get_f64(&["building", "chars", &key, "ap"])
                        .unwrap_or(1.0)
                        > 0.0
                        && state
                            .get_str(&["troop", "chars", &key, "charId"])
                            .is_some_and(|id| {
                                crate::mood::matches_described_faction(package, &id, desc)
                            })
                });
            Ok(Some(
                base + if has_partner {
                    percents.get(1).copied().unwrap_or(0.0)
                } else {
                    0.0
                },
            ))
        }
        "meet_spd_ext&P" => {
            let Some(name) = desc
                .split_once("如果<@cc.kw>")
                .and_then(|(_, rest)| rest.split_once("</>进驻在宿舍"))
                .map(|(name, _)| name)
            else {
                return Ok(None);
            };
            let matched = room_char_ids(state, "DORMITORY").iter().any(|id| {
                package
                    .record("character_table", "Characters", id)
                    .and_then(|record| record.str("Name"))
                    == Some(name)
            });
            let Some(value) = percent_values(desc).first().copied() else {
                return Ok(None);
            };
            Ok(Some(if matched {
                value
            } else {
                0.0
            }))
        }
        _ => Ok(None),
    }
}

/// 人力办公室技能对会客室的全局线索速度加成。
///
/// `hire_spd&clue` 的「每个招募位 … +5% 会客室线索搜集速度」不作用于办公室本身，
/// 而是全局影响会客室；这里扫描 HIRE 在岗干员并按技能族取最高。
fn hire_clue_bonus(state: &mut PlayerState, package: &Package, extra_recruit_slots: i64) -> f64 {
    let Some(slot_keys) = state.object_keys(&["building", "roomSlots"]) else {
        return 0.0;
    };
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    let mut best: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
    for slot_id in slot_keys {
        if state
            .get_str(&["building", "roomSlots", slot_id.as_str(), "roomId"])
            .as_deref()
            != Some("HIRE")
        {
            continue;
        }
        let members = state
            .get(&["building", "roomSlots", slot_id.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        for inst in members
            .iter()
            .filter_map(Value::as_i64)
            .filter(|id| *id > 0)
        {
            let key = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
                continue;
            };
            let char_level = state
                .get_i64(&["troop", "chars", key.as_str(), "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
                .unwrap_or(0);
            let ap = read_building_ap(state, &key).unwrap_or(1.0);
            for buff in active_buffs_with_slot_selection(
                package,
                &char_id,
                char_level,
                phase,
                "HIRE",
                ap <= 0.0,
                highest_per_slot,
            ) {
                let description = buff.description.as_str();
                if !description.contains("线索搜集速度") || !description.contains("每个招募位")
                {
                    continue;
                }
                let Some(anchor) = description.find("线索搜集速度") else {
                    continue;
                };
                let Some(per) = percent_values(&description[..anchor])
                    .last()
                    .copied()
                    .or_else(|| percent_values(&description[anchor..]).into_iter().next())
                else {
                    continue;
                };
                let value = per * extra_recruit_slots.max(0) as f64;
                let group = buff_family(&buff.buff_id).to_string();
                let entry = best.entry(group).or_insert(0.0);
                if value > *entry {
                    *entry = value;
                }
            }
        }
    }
    best.values().sum()
}

/// 控制中枢 `buff.meeting.speedUp`：中枢干员对会客室线索速度的全局加成。
fn control_meeting_speed_up(state: &mut PlayerState) -> f64 {
    let Some(slots) = state.object_keys(&["building", "rooms", "CONTROL"]) else {
        return 0.0;
    };
    let Some(slot_id) = slots.first() else {
        return 0.0;
    };
    state
        .get_f64(&[
            "building",
            "rooms",
            "CONTROL",
            slot_id.as_str(),
            "buff",
            "meeting",
            "speedUp",
        ])
        .unwrap_or(0.0)
}

/// 会客室等级基础效率（越界夹到 1..=3）。
fn phase_efficiency(level: i64) -> f64 {
    let index = (level.clamp(1, 3) - 1) as usize;
    MEETING_PHASE_EFFICIENCY[index]
}

/// 会客室线索搜集速度（取首个 MEETING 槽位；无干员/无内容包返回 None）。
pub fn meeting_speed(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<Option<MeetingSpeed>, RuleError> {
    let Some(package) = package else {
        return Ok(None);
    };
    let Some(slot_keys) = state.object_keys(&["building", "rooms", "MEETING"]) else {
        return Ok(None);
    };
    let Some(slot_id) = slot_keys.first().cloned() else {
        return Ok(None);
    };
    let Some(room) = state.get(&["building", "rooms", "MEETING", slot_id.as_str()]) else {
        return Ok(None);
    };
    meeting_speed_at(state, package, &slot_id, &room, None)
}

/// 会客室基础搜集速度（building_data.MeetingData.Phases[0].GatheringSpeed，缺省 100）。
fn gathering_speed(package: &Package) -> i64 {
    package
        .root_record(
            crate::construction::BUILDING_TABLE,
            crate::manufacture::BUILDING_DATA_CLASS,
        )
        .and_then(|root| root.table("MeetingData"))
        .and_then(|meeting| meeting.list("Phases"))
        .and_then(|phases| phases.table(0))
        .and_then(|phase| phase.i64("GatheringSpeed"))
        .filter(|value| *value > 0)
        .unwrap_or(100)
}

fn meeting_members(state: &mut PlayerState, slot: &str) -> Vec<i64> {
    state
        .get(&["building", "roomSlots", slot, "charInstIds"])
        .and_then(|ids| ids.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| id.as_i64().filter(|id| *id > 0))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
enum GuaranteeFaction {
    Rhine,
    Rhodes,
}

impl GuaranteeFaction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Rhine => "RHINE",
            Self::Rhodes => "RHODES",
        }
    }
}

#[derive(Deserialize, Serialize)]
struct SoloRun {
    members: Vec<i64>,
    inst: i64,
    faction: GuaranteeFaction,
    warmup_start: Option<i64>,
    through: i64,
    consumed: f64,
}

struct SoloConsumption {
    run: SoloRun,
    ap: f64,
    ap_at: f64,
    scale: f64,
}

impl SoloConsumption {
    fn load(
        state: &mut PlayerState,
        package: &Package,
        slot: &str,
        enabled_at: i64,
    ) -> Option<Self> {
        let members = meeting_members(state, slot);
        let mut sole = None;
        for &inst in &members {
            let key = inst.to_string();
            if state
                .get_f64(&["building", "chars", &key, "ap"])
                .unwrap_or(1.0)
                > 0.0
            {
                if sole.replace(inst).is_some() {
                    return None;
                }
            }
        }
        let inst = sole?;
        let key = inst.to_string();
        let char_id = state.get_str(&["troop", "chars", &key, "charId"])?;
        let level = state
            .get_i64(&["troop", "chars", &key, "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", &key, "evolvePhase"])
            .unwrap_or(0);
        // 2.7.91 内容包：两档均为严格超过 16 心情，分别保证莱茵生命、罗德岛制药。
        let faction = active_buffs_with_slot_selection(
            package, &char_id, level, phase, "MEETING", false, true,
        )
        .iter()
        .find_map(|buff| match buff.buff_id.as_str() {
            "meet_spd&condChar_mustget[000]" => Some(GuaranteeFaction::Rhine),
            "meet_spd&condChar_mustget[100]" => Some(GuaranteeFaction::Rhodes),
            _ => None,
        })?;
        let base = ["building", "chars", key.as_str()];
        let ap = state.get_f64(&[base[0], base[1], base[2], "ap"])?;
        let ap_at = state.get_f64(&[base[0], base[1], base[2], "lastApAddTime"])?;
        let scale = state
            .get_f64(&[base[0], base[1], base[2], "changeScale"])
            .unwrap_or(0.0);
        if scale > 0.0 {
            return None;
        }
        let warmup_start = if state
            .get_str(&[base[0], base[1], base[2], "warmupSlot"])
            .as_deref()
            == Some(slot)
        {
            state
                .get_i64(&[base[0], base[1], base[2], "warmupTs"])
                .zip(state.get_i64(&[base[0], base[1], base[2], "warmupSec"]))
                .map(|(ts, sec)| ts.saturating_sub(sec.max(0)))
        } else {
            None
        };
        let previous: Option<SoloRun> = ext_get(state, &["clue", "guaranteeRun", slot])
            .and_then(|value| serde_json::from_value(value).ok());
        let previous = previous.filter(|run| {
            run.members == members
                && run.inst == inst
                && run.faction == faction
                && run
                    .warmup_start
                    .zip(warmup_start)
                    .is_none_or(|(old, new)| old == new)
        });
        let cursor = crate::accrue::building_clock(state).unwrap_or(enabled_at);
        let through = previous
            .as_ref()
            .map_or(cursor, |run| run.through.max(cursor))
            .max(enabled_at)
            .max(warmup_start.unwrap_or(enabled_at));
        let run = SoloRun {
            members,
            inst,
            faction,
            warmup_start,
            through,
            consumed: previous.map_or(0.0, |run| run.consumed),
        };
        Some(Self {
            run,
            ap,
            ap_at,
            scale,
        })
    }

    fn ap_at(&self, time: i64) -> f64 {
        let elapsed = time as f64 - self.ap_at;
        if elapsed <= 0.0 || self.scale == 0.0 {
            self.ap
        } else {
            (self.ap + elapsed * self.scale).clamp(0.0, MAX_AP as f64)
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct PendingGuarantee {
    faction: GuaranteeFaction,
    /// 已被某一条满库滞留线索锁定；未锁定的保底不能用于先前完成的线索。
    held: bool,
}

struct GuaranteeAccrual {
    solo: Option<SoloConsumption>,
    pending: Option<PendingGuarantee>,
}

impl GuaranteeAccrual {
    fn load(state: &mut PlayerState, package: &Package, slot: &str, enabled_at: i64) -> Self {
        Self {
            solo: SoloConsumption::load(state, package, slot, enabled_at),
            pending: ext_get(state, &["clue", "guaranteePending", slot])
                .and_then(|value| serde_json::from_value(value).ok()),
        }
    }

    fn accrue_to(&mut self, now: i64) {
        let Some(solo) = &mut self.solo else { return };
        if now <= solo.run.through {
            return;
        }
        let after = solo.ap_at(now);
        if self.pending.is_none() {
            solo.run.consumed += (solo.ap_at(solo.run.through) - after).max(0.0);
            if solo.run.consumed > (16 * MOOD_AP_PER_POINT) as f64 {
                self.pending = Some(PendingGuarantee {
                    faction: solo.run.faction,
                    held: false,
                });
                solo.run.consumed = 0.0;
            }
        }
        solo.run.through = now;
        if after <= 0.0 {
            self.solo = None;
        }
    }

    fn finish_clue(&mut self, already_held: bool, full: bool) -> Option<&'static str> {
        let pending = self
            .pending
            .as_mut()
            .filter(|pending| pending.held == already_held)?;
        if full {
            pending.held = true;
            Some(pending.faction.as_str())
        } else {
            let faction = pending.faction.as_str();
            self.pending = None;
            Some(faction)
        }
    }

    fn store(self, state: &mut PlayerState, slot: &str) -> Result<bool, RuleError> {
        let run_path = ["clue", "guaranteeRun", slot];
        let run_changed = match self.solo.filter(|solo| solo.run.consumed > 0.0) {
            Some(solo) => ext_set(state, &run_path, json!(solo.run))?,
            None => ext_remove(state, &run_path)?,
        };
        let pending_path = ["clue", "guaranteePending", slot];
        let pending_changed = match self.pending {
            Some(pending) => ext_set(state, &pending_path, json!(pending))?,
            None => ext_remove(state, &pending_path)?,
        };
        Ok(run_changed || pending_changed)
    }
}

fn completion_delay(remaining: i64, speed: i64) -> i64 {
    remaining / speed + i64::from(remaining % speed != 0)
}

/// 当前速率下下一个完成秒。满库时只推进到首条滞留；已有滞留则等空位。
pub fn next_clue_completion(
    state: &mut PlayerState,
    package: &Package,
    constants: &ClueConstants,
    cursor: i64,
) -> Result<Option<i64>, RuleError> {
    next_clue_completion_at(state, package, constants, cursor, None)
}

pub(crate) fn next_clue_completion_at(
    state: &mut PlayerState,
    package: &Package,
    constants: &ClueConstants,
    cursor: i64,
    fixed_calendar: Option<i64>,
) -> Result<Option<i64>, RuleError> {
    let Some(enabled_at) = ext_get_i64(state, GUARANTEE_ENABLED_AT) else {
        return Ok(None);
    };
    if enabled_at > cursor {
        return Ok(None);
    }
    let Some(earliest) = cursor.checked_add(1) else {
        return Ok(None);
    };
    let threshold = CLUE_BASE_SECONDS.saturating_mul(gathering_speed(package));
    let mut next = None;
    for slot in state
        .object_keys(&["building", "rooms", "MEETING"])
        .unwrap_or_default()
    {
        let Some(room) = state.get(&["building", "rooms", "MEETING", &slot]) else {
            continue;
        };
        let last = room["lastUpdateTime"].as_i64().unwrap_or(cursor);
        let remaining = threshold.saturating_sub(room["processPoint"].as_i64().unwrap_or(0));
        let at = if remaining <= 0 {
            let own_count = room["ownStock"].as_array().map_or(0, Vec::len) as i64;
            if own_count >= constants.inventory_limit {
                continue;
            }
            last
        } else {
            let Some(speed) =
                meeting_speed_at(state, package, &slot, &room, fixed_calendar)?.filter(|speed| speed.speed > 0)
            else {
                continue;
            };
            last.saturating_add(completion_delay(remaining, speed.speed))
        }
        .max(earliest);
        next = Some(next.map_or(at, |old: i64| old.min(at)));
    }
    Ok(next)
}

/// 每日线索边界：跨日时清掉上一日的 dailyReward（官方 4:00 重置），返回是否改动。
fn refresh_daily_boundary(
    state: &mut PlayerState,
    room: &mut Value,
    now: i64,
) -> Result<bool, RuleError> {
    let today = local_day(now);
    if ext_get_i64(state, &DAILY_CLUE_DAY) == Some(today) {
        return Ok(false);
    }
    let had_reward = room
        .get("dailyReward")
        .map(|value| !value.is_null())
        .unwrap_or(false);
    if had_reward {
        room["dailyReward"] = Value::Null;
    }
    ext_set_i64(state, &DAILY_CLUE_DAY, today)?;
    Ok(had_reward)
}

/// For fast-forward, persist a per-account completion number independent of request boundaries.
/// A full room remembers the same draw number until the already completed clue is released.
fn fast_forward_clue_serial(
    state: &mut PlayerState, slot: &str, held: bool, full: bool,
) -> Result<Option<i64>, RuleError> {
    let held_key = ["clue", "fastForwardHeldSerial", slot];
    if held {
        let serial = ext_get_i64(state, &held_key);
        if !full {
            crate::ext::ext_remove(state, &held_key)?;
        }
        return Ok(serial);
    }
    let key = ["clue", "fastForwardDrawSerial"];
    let serial = ext_get_i64(state, &key).unwrap_or(0).max(0).checked_add(1)
        .ok_or_else(|| RuleError::internal("线索序号溢出"))?;
    ext_set_i64(state, &key, serial)?;
    if full {
        ext_set_i64(state, &held_key, serial)?;
    }
    Ok(Some(serial))
}

/// 生产一张会客室线索（确定性伪随机；WAL 重放按 uid/now/salt 复现）。
fn make_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
    (seed_time, salt): (i64, u64),
    stable_serial: Option<i64>,
    guaranteed: Option<&str>,
) -> Result<(Value, String), RuleError> {
    let uid = state
        .get_str(&["status", "uid"])
        .unwrap_or_else(|| "0".to_string());
    let nick_name = state.get_str(&["status", "nickName"]).unwrap_or_default();
    let nick_number = state.get_str(&["status", "nickNumber"]).unwrap_or_default();
    let faction =
        guaranteed.map_or_else(|| pick_faction(constants, &uid, seed_time, salt), str::to_owned);
    let number = 1 + (roll(&uid, seed_time, salt ^ 0xF0) * 3.0) as i64;
    let serial = stable_serial.map(|serial| 10_000_u64 + serial as u64)
        .unwrap_or_else(|| 1000 + (roll(&uid, seed_time, salt ^ 0x0F) * 9000.0) as u64);
    let clue_id = format!("{uid}#{serial}#{now}");
    let clue = json!({
        "id": clue_id,
        "type": faction,
        "number": number,
        "uid": uid,
        "name": nick_name,
        "nickNum": nick_number,
        "chars": [],
        "inUse": 0,
        "ts": now.saturating_add(constants.expiry_seconds()),
    });
    Ok((clue, clue_id))
}

/// 会客室按时间推进线索搜集（基建 tick 调用；官方 20 小时/份、满库滞留第 11 份）。
pub fn accrue_meeting(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &ClueConstants,
    now: i64,
) -> Result<MeetingAccrual, RuleError> {
    accrue_meeting_interval(state, package, constants, now, None)
}

pub(crate) fn accrue_meeting_interval(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &ClueConstants,
    now: i64,
    fixed_calendar: Option<i64>,
) -> Result<MeetingAccrual, RuleError> {
    let calendar = fixed_calendar.unwrap_or(now);
    let mut outcome = MeetingAccrual::default();
    let Some(package) = package else {
        return Ok(outcome);
    };
    let Some(slot_keys) = state.object_keys(&["building", "rooms", "MEETING"]) else {
        return Ok(outcome);
    };
    let threshold = CLUE_BASE_SECONDS.saturating_mul(gathering_speed(package));
    let enabled_at = ext_get_i64(state, GUARANTEE_ENABLED_AT).filter(|&at| at < now);
    let use_tendency = tendency_enabled(state);
    let earliest_work = ext_get_i64(state, ELAPSED_IDLE).map(|since| {
        crate::accrue::building_clock(state).unwrap_or(since).max(since)
    });
    for slot_id in slot_keys {
        let Some(old) = state.get(&["building", "rooms", "MEETING", slot_id.as_str()]) else {
            continue;
        };
        let mut room = old.clone();
        if refresh_daily_boundary(state, &mut room, calendar)? {
            outcome.changed = true;
        }
        let last = room
            .get("lastUpdateTime")
            .and_then(Value::as_i64)
            .unwrap_or(now);
        let last = last.max(earliest_work.unwrap_or(last));
        let initial = room["processPoint"].as_i64().unwrap_or(0);
        let held = enabled_at.is_some() && initial >= threshold;
        let speed = meeting_speed_at(state, package, &slot_id, &room, fixed_calendar)?;
        if speed.is_none() && !held {
            // 无干员不搜集，先前完成的滞留线索除外。
            if earliest_work.is_some() && now >= last {
                room["lastUpdateTime"] = json!(now);
            }
            if let Some(at) = enabled_at {
                let mut guarantee = GuaranteeAccrual::load(state, package, &slot_id, at);
                guarantee.accrue_to(now);
                outcome.changed |= guarantee.store(state, &slot_id)?;
            }
            if room != old {
                commit_room(state, &slot_id, &old, &room)?;
                refresh_clue_flag(state, &room)?;
            }
            continue;
        }
        let rate = speed.as_ref().map_or(0, |speed| speed.speed);
        outcome.speed = rate;
        if now < last && crate::accrue::building_clock(state).is_some() {
            continue;
        }
        let mut guarantee =
            enabled_at.map(|at| GuaranteeAccrual::load(state, package, &slot_id, at));
        let mut process = if held {
            // 空位出现的精确时刻不在 room 里；兑现时不补算停工期间的搜集进度。
            threshold
        } else {
            initial.saturating_add(now.saturating_sub(last).max(0).saturating_mul(rate))
        };
        let mut own = array_of(&room, "ownStock");
        let mut produced = 0usize;
        let mut remaining = threshold.saturating_sub(initial);
        while process >= threshold {
            let full = own.len() as i64 >= constants.inventory_limit;
            let completed_at = if held || rate <= 0 {
                now
            } else {
                last.saturating_add(completion_delay(remaining, rate)).min(now)
            };
            let faction = guarantee.as_mut().and_then(|guarantee| {
                // 与 elapsed 的完成边界共用业务秒向上取整，不能用整个 tick 的 AP 给较早的产物。
                guarantee.accrue_to(completed_at);
                guarantee.finish_clue(held, full)
            });
            let salt = 1 + own.len() as u64;
            let stable_serial = if fixed_calendar.is_some() {
                fast_forward_clue_serial(state, &slot_id, held, full)?
            } else if held && !full {
                // A clue completed by fast-forward may be released by a later natural tick.
                fast_forward_clue_serial(state, &slot_id, true, false)?
            } else {
                None
            };
            let draw = stable_serial.map_or((completed_at, salt), |serial| (0, (serial as u64) ^ 0xB17D_0000_517E_0000));
            let weighted = if use_tendency {
                tendency::complete(
                    state, package, constants, &slot_id, &room,
                    (completed_at, fixed_calendar.unwrap_or(completed_at)), draw, faction, (held, full),
                )?
            } else {
                None
            };
            if full {
                // 满库滞留：第 11 份完成后停工，进度停在阈值（腾出空位后自动入库）。
                process = threshold;
                break;
            }
            process -= threshold;
            remaining = remaining.saturating_add(threshold);
            let (clue, _) = make_clue(
                state, constants, calendar,
                if stable_serial.is_some() { draw } else { (now, salt) },
                stable_serial, weighted.as_deref().or(faction),
            )?;
            own.push(clue);
            produced += 1;
        }
        room["ownStock"] = Value::Array(own);
        room["processPoint"] = json!(process);
        room["lastUpdateTime"] = json!(now);
        if speed.is_some() {
            room["speed"] = json!(rate);
        }
        if produced > 0 {
            let credit = constants.output_basic_bonus.saturating_mul(produced as i64);
            add_social_point(state, credit)?;
            outcome.clues += produced;
            outcome.changed = true;
        }
        if room != old {
            commit_room(state, &slot_id, &old, &room)?;
            refresh_clue_flag(state, &room)?;
            outcome.changed = true;
        }
        if let Some(mut guarantee) = guarantee {
            guarantee.accrue_to(now);
            outcome.changed |= guarantee.store(state, &slot_id)?;
        }
    }
    Ok(outcome)
}

/// 指定会客室槽位的搜集速度（accrue_meeting 内部复用，避免重复读房间）。
fn meeting_speed_at(
    state: &mut PlayerState,
    package: &Package,
    slot_id: &str,
    room: &Value,
    fixed_calendar: Option<i64>,
) -> Result<Option<MeetingSpeed>, RuleError> {
    let level = state
        .get_i64(&["building", "roomSlots", slot_id, "level"])
        .unwrap_or(1);
    let members = meeting_members(state, slot_id);
    if members.is_empty() {
        return Ok(None);
    }
    let clock = crate::accrue::building_clock(state);
    let elapsed_clock_active = clock.is_some();
    // 仅在具名技能需要比对同伴时建索引，同一次速度计算内复用。
    let mut names = None;
    let in_exchange = match fixed_calendar.or(clock) {
        Some(cursor) => room["infoShare"]["ts"]
            .as_i64()
            .is_some_and(|deadline| deadline > cursor),
        None => room
            .get("board")
            .and_then(Value::as_object)
            .is_some_and(|board| !board.is_empty()),
    };
    let mut deficit = 0.0;
    let mut skill_bonus = 0.0;
    let extra_recruit_slots = crate::resource_points::extra_recruit_slots_from_state(state);
    let count = members.len() as i64;
    let working_count = members
        .iter()
        .filter(|inst| {
            state
                .get_f64(&["building", "chars", &inst.to_string(), "ap"])
                .unwrap_or(1.0)
                > 0.0
        })
        .count() as i64;
    // 未写入 elapsed 游标的旧 WAL 沿用原按槽位人数判定。
    let condition_members = if elapsed_clock_active {
        working_count
    } else {
        count
    };
    let control_char_ids = room_char_ids(state, "CONTROL");
    let mut resource_pool = None;
    for &inst in &members {
        let key = inst.to_string();
        let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
            continue;
        };
        let char_level = state
            .get_i64(&["troop", "chars", key.as_str(), "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
            .unwrap_or(0);
        let ap = read_building_ap(state, &key).unwrap_or(1.0);
        let dispersed = ap <= 0.0;
        deficit += char_clue_bonus(char_rarity_index(package, &char_id), phase, dispersed);
        let buffs = active_buffs_with_slot_selection(
            package,
            &char_id,
            char_level,
            phase,
            "MEETING",
            dispersed,
            elapsed_clock_active,
        );
        let control_condition_active = buffs
            .iter()
            .filter(|buff| buff.buff_id.starts_with("meet_spd_notOwned_P"))
            .all(|buff| {
                let Some(name) = named_control_room_condition(&buff.description) else {
                    return false;
                };
                let Some(char_id) = names
                    .get_or_insert_with(|| load_char_names(package))
                    .id_by_name(name)
                else {
                    return false;
                };
                control_char_ids
                    .iter()
                    .any(|stationed| stationed == char_id)
            });
        // 各条件读同一段进驻和心情快照，先算特殊技能，避免两条回调同时借用状态。
        let mut special = HashMap::new();
        if elapsed_clock_active {
            for buff in &buffs {
                if let Some(value) =
                    meeting_special_speed(state, package, inst, &members, buff, &mut resource_pool)?
                {
                    special.insert(buff.buff_id.as_str(), value);
                }
            }
        }
        skill_bonus += skill_speed_bonus(
            &buffs,
            condition_members,
            in_exchange,
            extra_recruit_slots,
            elapsed_clock_active.then(|| {
                state
                    .get_i64(&["building", "chars", &key, "warmupSec"])
                    .unwrap_or(0)
            }),
            control_condition_active,
            |name| {
                if count < 2
                    || state
                        .get_f64(&["building", "chars", &key, "ap"])
                        .unwrap_or(1.0)
                        <= 0.0
                {
                    return false;
                }
                let Some(partner_id) = names
                    .get_or_insert_with(|| load_char_names(package))
                    .id_by_name(name)
                else {
                    return false;
                };
                members.iter().any(|&other| {
                    if other == inst {
                        return false;
                    }
                    let key = other.to_string();
                    state
                        .get_f64(&["building", "chars", &key, "ap"])
                        .unwrap_or(1.0)
                        > 0.0
                        && state
                            .get_str(&["troop", "chars", &key, "charId"])
                            .as_deref()
                            == Some(partner_id)
                })
            },
            |buff| special.get(buff.buff_id.as_str()).copied(),
        );
    }
    skill_bonus += hire_clue_bonus(state, package, extra_recruit_slots);
    let total_comfort: i64 = state
        .get(&["building", "rooms", "DORMITORY"])
        .and_then(|value| value.as_object().cloned())
        .map(|rooms| {
            rooms
                .values()
                .map(|room| room.get("comfort").and_then(Value::as_i64).unwrap_or(0))
                .sum()
        })
        .unwrap_or(0);
    let multiplier = phase_efficiency(level)
        + comfort_clue_bonus(total_comfort)
        + deficit
        + skill_bonus
        + control_meeting_speed_up(state);
    let speed = (gathering_speed(package) as f64 * multiplier).round() as i64;
    Ok(Some(MeetingSpeed {
        speed,
        multiplier,
        skill_bonus,
    }))
}
fn array_of<'a>(room: &'a Value, key: &str) -> Vec<Value> {
    room.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn find_clue(list: &[Value], id: &str) -> Option<usize> {
    list.iter()
        .position(|clue| clue.get("id").and_then(Value::as_str) == Some(id))
}

fn board_of(room: &Value) -> Value {
    room.get("board")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}

/// 清理留言板中指向指定线索 id 的条目（board = {[type]: clueId}）。
fn clear_board_entry(room: &mut Value, clue_id: &str) -> bool {
    let mut board = board_of(room);
    let mut changed = false;
    if let Some(map) = board.as_object_mut() {
        let dead: Vec<String> = map
            .iter()
            .filter(|(_, id)| id.as_str() == Some(clue_id))
            .map(|(ty, _)| ty.clone())
            .collect();
        for ty in dead {
            map.remove(&ty);
            changed = true;
        }
    }
    if changed {
        room["board"] = board;
    }
    changed
}

/// 每日线索结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DailyClueOutcome {
    /// 是否真的发放了一张线索。
    pub granted: bool,
    /// 抽中的阵营。
    pub faction: String,
    /// 新线索 id。
    pub clue_id: String,
    /// 发放后的社交点（日志用）。
    pub social_point: i64,
}

/// 获取每日线索（每日一条；空会客室/已领/满库时不发放）。
pub fn get_daily_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> Result<DailyClueOutcome, RuleError> {
    let mut outcome = DailyClueOutcome::default();
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    // 跨日：清掉上一日已领的 dailyReward（官方每日 4:00 重置），当日可再次领取。
    let boundary_changed = refresh_daily_boundary(state, &mut room, now)?;
    // 当日已有 dailyReward（官方存档为对象；历史存档可能是 null）→ 已领
    if room
        .get("dailyReward")
        .map(|value| !value.is_null())
        .unwrap_or(false)
    {
        if boundary_changed {
            commit_room(state, &slot_id, &old, &room)?;
            refresh_clue_flag(state, &room)?;
        }
        return Ok(outcome);
    }
    if !meeting_staffed(state) {
        if boundary_changed {
            commit_room(state, &slot_id, &old, &room)?;
            refresh_clue_flag(state, &room)?;
        }
        return Ok(outcome);
    }
    let mut own = array_of(&room, "ownStock");
    if own.len() as i64 >= constants.inventory_limit {
        if boundary_changed {
            commit_room(state, &slot_id, &old, &room)?;
            refresh_clue_flag(state, &room)?;
        }
        return Ok(outcome);
    }
    let uid = state
        .get_str(&["status", "uid"])
        .unwrap_or_else(|| "0".to_string());
    let nick_name = state.get_str(&["status", "nickName"]).unwrap_or_default();
    let nick_number = state.get_str(&["status", "nickNumber"]).unwrap_or_default();
    let faction = pick_faction(constants, &uid, now, 1);
    let number = 1 + (roll(&uid, now, 2) * 3.0) as i64;
    let serial = 1000 + (roll(&uid, now, 3) * 9000.0) as i64;
    let clue_id = format!("{uid}#{serial}#{now}");
    let clue = json!({
        "id": clue_id,
        "type": faction,
        "number": number,
        "uid": uid,
        "name": nick_name,
        "nickNum": nick_number,
        "chars": [],
        "inUse": 0,
        "ts": now.saturating_add(constants.expiry_seconds()),
    });
    own.push(clue.clone());
    room["ownStock"] = Value::Array(own);
    room["dailyReward"] = clue.clone();
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, constants.output_basic_bonus)?;
    refresh_clue_flag(state, &room)?;
    outcome.granted = true;
    outcome.faction = faction;
    outcome.clue_id = clue_id;
    outcome.social_point = social_point;
    Ok(outcome)
}

/// 发送线索结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SendClueOutcome {
    /// 是否真的送出了一张线索。
    pub sent: bool,
    /// 送出的线索 id（空 = 未发送）。
    pub clue_id: String,
    /// 发送后的社交点（日志用）。
    pub social_point: i64,
}

/// 发送线索（ownStock → receiveStock，自环投给自己且身份字段保持自己）；成功后推进 `SendClue` 任务。
///
/// 只有手动发送（/building/sendClue）计任务；自动发送走内部的 `send_clue_inner`，与参考实现一致。
pub fn send_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    package: Option<&Package>,
    clue_id: &str,
    friend_id: &str,
    now: i64,
) -> Result<SendClueOutcome, RuleError> {
    let outcome = send_clue_inner(state, constants, clue_id, friend_id, now)?;
    if outcome.sent {
        if let Some(package) = package {
            crate::mission::on_send_clue(state, package, now)?;
        }
    }
    Ok(outcome)
}

/// 发送线索的实际状态写入（自动发送复用，不推进任务）。
fn send_clue_inner(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_id: &str,
    friend_id: &str,
    now: i64,
) -> Result<SendClueOutcome, RuleError> {
    let mut outcome = SendClueOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    let Some(index) = find_clue(&own, clue_id) else {
        return Ok(outcome);
    };
    let mut clue = own.remove(index);
    if friend_id.is_empty() {
        return Ok(outcome);
    }
    // 单账号自环：线索投给本玩家，uid/name/nickNum 保持原样（不再改写成 friendId）。
    clue["ts"] = json!(now.saturating_add(constants.expiry_seconds()));
    let mut receive = array_of(&room, "receiveStock");
    receive.push(clue);
    room["ownStock"] = Value::Array(own);
    room["receiveStock"] = Value::Array(receive);
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, constants.transfer_bonus)?;
    refresh_clue_flag(state, &room)?;
    outcome.sent = true;
    outcome.clue_id = clue_id.to_string();
    outcome.social_point = social_point;
    Ok(outcome)
}

/// 自动发送线索（送出库存里的第一张）。
pub fn send_clue_auto(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> Result<SendClueOutcome, RuleError> {
    let mut outcome = SendClueOutcome::default();
    let Some((_, room)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let own = array_of(&room, "ownStock");
    let Some(first) = own.first() else {
        return Ok(outcome);
    };
    let clue_id = first
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // 自动发送只取线索自身 uid 做空判（单账号自环不改写身份）。
    let friend_id = first
        .get("uid")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    outcome = send_clue_inner(state, constants, &clue_id, &friend_id, now)?;
    Ok(outcome)
}

/// 可赠送的库存线索：必须尚未过期、未上板，且有可定位的真实 id。
fn giftable_clue(clue: &Value, now: i64) -> bool {
    clue.get("id")
        .and_then(Value::as_str)
        .map(|id| !id.is_empty())
        .unwrap_or(false)
        && clue.get("inUse").and_then(Value::as_i64) == Some(0)
        && clue
            .get("ts")
            .and_then(Value::as_i64)
            .map(|ts| ts > now)
            .unwrap_or(false)
}

/// 官方线索 uid 为整数，兼容既有存档中的字符串表示；不改写原字段。
fn clue_uid(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|uid| !uid.is_empty())
        .map(str::to_string)
        .or_else(|| value.as_i64().map(|uid| uid.to_string()))
}

/// 校验跨玩家投递对象；不以库存数量或裸 clue id 推测接收上限／全局唯一性。
fn validate_clue_gift(constants: &ClueConstants, gift: &Value, now: i64) -> Result<(), RuleError> {
    if !gift.is_object() || !giftable_clue(gift, now) {
        return Err(RuleError::bad_request("线索不存在、已过期或正在使用"));
    }
    let faction = gift.get("type").and_then(Value::as_str);
    if !constants
        .factions
        .iter()
        .any(|known| Some(known.as_str()) == faction)
    {
        return Err(RuleError::bad_request("线索阵营无效"));
    }
    let valid_number = gift
        .get("number")
        .and_then(Value::as_i64)
        .map(|number| (1..=i64::from(i32::MAX)).contains(&number))
        .unwrap_or(false);
    if !valid_number
        || gift.get("uid").and_then(clue_uid).is_none()
        || gift.get("name").and_then(Value::as_str).is_none()
        || gift.get("nickNum").and_then(Value::as_str).is_none()
    {
        return Err(RuleError::bad_request("线索来源字段无效"));
    }
    let Some(chars) = gift.get("chars").and_then(Value::as_array) else {
        return Err(RuleError::bad_request("线索干员字段无效"));
    };
    for character in chars {
        let char_id = character.get("charId").and_then(Value::as_str);
        let valid_numbers = ["level", "evolvePhase"].iter().all(|key| {
            character
                .get(key)
                .and_then(Value::as_i64)
                .map(|number| (0..=i64::from(i32::MAX)).contains(&number))
                .unwrap_or(false)
        });
        if !char_id.map(|id| !id.is_empty()).unwrap_or(false) || !valid_numbers {
            return Err(RuleError::bad_request("线索干员字段无效"));
        }
    }
    Ok(())
}

/// 旧服务端会把领取的外来线索移到 ownStock。只用本地投递回执、
/// 稳定事件 ID 与发送/接收归属共同证明它确实是他人投递的线索。
fn proven_received_clue(state: &mut PlayerState, clue: &Value, recipient: &str) -> bool {
    let Some(id) = clue.get("id").and_then(Value::as_str) else {
        return false;
    };
    let mut parts = id.splitn(4, ':');
    let (Some("clue"), Some(sender), Some(target), Some(source_id)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    target == recipient
        && sender != recipient
        && !source_id.is_empty()
        && sender.parse::<i32>().is_ok_and(|uid| uid > 0)
        && clue.get("uid").and_then(clue_uid).as_deref() == Some(sender)
        && ext_get_i64(state, &["socialReceipts", id]).is_some_and(|sent| sent > 0)
}

/// 自动派发选择库存顺序中的第一张可转赠自有线索，不重置有效期或改库存。
pub fn first_giftable_clue_id(state: &mut PlayerState, now: i64) -> Option<String> {
    let uid = state.get(&["status", "uid"]).as_ref().and_then(clue_uid)?;
    let (_, room) = load_meeting(state)?;
    room.get("ownStock")?
        .as_array()?
        .iter()
        .find(|clue| giftable_clue(clue, now) && !proven_received_clue(state, clue, &uid))?
        .get("id")?
        .as_str()
        .map(str::to_string)
}

/// 从源玩家准备跨玩家礼物；目标存在性／好友关系由调用方校验。
///
/// 保留线索原有来源与 id，只重置赠送后的有效期。源扣除、奖金与手动任务推进
/// 应在调用方的候选状态上执行；跨玩家 WAL 提交失败时由外层丢弃候选状态。
/// 旧 `send_clue`／`send_clue_auto` 留给历史 OP_CLUE 重放，不复用其自环语义。
pub fn prepare_clue_gift(
    state: &mut PlayerState,
    constants: &ClueConstants,
    package: Option<&Package>,
    clue_id: &str,
    friend_id: &str,
    now: i64,
    count_mission: bool,
) -> Result<Value, RuleError> {
    let source_uid = state
        .get(&["status", "uid"])
        .and_then(|value| clue_uid(&value))
        .ok_or_else(|| RuleError::bad_request("线索赠送来源账号无效"))?;
    if clue_id.is_empty() || friend_id.is_empty() || friend_id == source_uid {
        return Err(RuleError::bad_request("线索赠送目标无效"));
    }
    let (slot_id, old) =
        load_meeting(state).ok_or_else(|| RuleError::bad_request("会客室不存在"))?;
    let mut own = old
        .get("ownStock")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| RuleError::bad_request("自有线索库存不存在"))?;
    let index = find_clue(&own, clue_id).ok_or_else(|| RuleError::bad_request("自有线索不存在"))?;
    validate_clue_gift(constants, &own[index], now)?;
    if proven_received_clue(state, &own[index], &source_uid) {
        return Err(RuleError::bad_request("好友赠送的线索不能再次赠送"));
    }
    let mut gift = own.remove(index);
    gift["ts"] = json!(now.saturating_add(constants.expiry_seconds()));
    let mut room = old.clone();
    room["ownStock"] = Value::Array(own);
    commit_room(state, &slot_id, &old, &room)?;
    add_social_point(state, constants.transfer_bonus)?;
    if count_mission {
        if let Some(package) = package {
            crate::mission::on_send_clue(state, package, now)?;
        }
    }
    refresh_clue_flag(state, &room)?;
    Ok(gift)
}

/// 接收真实跨玩家礼物到线索盒；事件幂等由外层 WAL／投递事件 id 负责。
///
/// 不按裸 clue id 去重，不发源玩家奖金／任务进度，也不自动领取入 ownStock。
/// InventoryLimit 仅有自有库存依据，不能据此限制待领取 receiveStock。
pub fn accept_clue_gift(
    state: &mut PlayerState,
    constants: &ClueConstants,
    gift: &Value,
    now: i64,
) -> Result<(), RuleError> {
    validate_clue_gift(constants, gift, now)?;
    let receiver_uid = state
        .get(&["status", "uid"])
        .and_then(|value| clue_uid(&value))
        .ok_or_else(|| RuleError::bad_request("线索接收账号无效"))?;
    if gift.get("uid").and_then(clue_uid).as_deref() == Some(receiver_uid.as_str()) {
        return Err(RuleError::bad_request("不能接收自己的赠送线索"));
    }
    let (slot_id, old) =
        load_meeting(state).ok_or_else(|| RuleError::bad_request("会客室不存在"))?;
    let mut receive = match old.get("receiveStock") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(receive)) => receive.clone(),
        Some(_) => return Err(RuleError::bad_request("线索接收库存无效")),
    };
    receive.push(gift.clone());
    let mut room = old.clone();
    room["receiveStock"] = Value::Array(receive);
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)
}

/// 接收线索结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReceiveClueOutcome {
    /// 实际接收的线索数。
    pub received: i64,
    /// 本次发放的信用合计。
    pub social_point: i64,
}

/// 以国服 04:00 为界，维护原生信用预览使用的会客室 received。
///
/// 旧版仅保留无日期的私有计数。首次见到该槽位时保守沿用已知较大值，
/// 不重新发放过去的奖励；之后只在明确更晚的游戏日清零。
pub fn refresh_received_clue_day(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    let Some(slot) = state
        .object_keys(&["building", "rooms", "MEETING"])
        .and_then(|slots| slots.into_iter().next())
    else {
        return Ok(());
    };
    let today = crate::reset::game_day_key(now);
    let day_path = ["clue", "receivedDay", slot.as_str()];
    let previous = ext_get_i64(state, &day_path);
    if previous.is_some_and(|day| day >= today) {
        return Ok(());
    }
    let path = ["building", "rooms", "MEETING", slot.as_str(), "received"];
    let visible = state.get_i64(&path);
    let next = match previous {
        Some(_) => 0,
        None => {
            let legacy = ext_get_i64(state, &["clue", "receiveCount", slot.as_str()]).unwrap_or(0);
            visible.unwrap_or(0).max(legacy).clamp(0, i64::from(i32::MAX))
        }
    };
    if visible.is_some_and(|value| value != next) || (visible.is_none() && next != 0) {
        state.set_i64(&path, next)?;
    }
    ext_set_i64(state, &day_path, today)?;
    Ok(())
}

/// 旧的无时间轴接口保留原结算行为。
pub fn receive_clue_to_stock(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_ids: &[String],
) -> Result<ReceiveClueOutcome, RuleError> {
    receive_clue_to_stock_inner(state, constants, clue_ids, None)
}

/// 现行客户端领取：只对实际领取的线索递增原生计数，未领取不改变信用。
pub fn receive_clue_to_stock_at(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_ids: &[String],
    now: i64,
) -> Result<ReceiveClueOutcome, RuleError> {
    refresh_received_clue_day(state, now)?;
    receive_clue_to_stock_inner(state, constants, clue_ids, Some(now))
}

fn receive_clue_to_stock_inner(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_ids: &[String],
    now: Option<i64>,
) -> Result<ReceiveClueOutcome, RuleError> {
    let wire_counter = now.is_some();
    let mut outcome = ReceiveClueOutcome::default();
    if clue_ids.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    let mut receive = array_of(&room, "receiveStock");
    let legacy_count_path = ["clue", "receiveCount", slot_id.as_str()];
    let mut receive_count = if wire_counter {
        room.get("received").and_then(Value::as_i64).unwrap_or(0)
    } else {
        ext_get_i64(state, &legacy_count_path).unwrap_or(0)
    };
    let mut credits = 0i64;
    for id in clue_ids {
        let Some(index) = find_clue(&receive, id) else {
            continue;
        };
        // 与待领箱同一有效区间：有明确到期时间的线索只在截止前可领取。
        // 旧档缺少时间的记录仍按原方式领取，这里不清理库存或补造时间。
        if now.is_some_and(|now| {
            receive[index]
                .get("ts")
                .and_then(Value::as_i64)
                .is_some_and(|ts| ts <= now)
        }) {
            continue;
        }
        let clue = receive.remove(index);
        own.push(clue);
        let bonus = constants.receive_bonus(receive_count.saturating_add(1));
        credits = credits.saturating_add(bonus);
        if wire_counter {
            receive_count = receive_count.saturating_add(1).min(i64::from(i32::MAX));
        } else if bonus > 0 {
            receive_count += 1;
        }
        outcome.received += 1;
    }
    if outcome.received == 0 {
        return Ok(outcome);
    }
    room["ownStock"] = Value::Array(own);
    room["receiveStock"] = Value::Array(receive);
    if wire_counter {
        room["received"] = json!(receive_count);
    } else if receive_count > 0 {
        ext_set_i64(state, &legacy_count_path, receive_count)?;
    }
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, credits)?;
    refresh_clue_flag(state, &room)?;
    outcome.social_point = social_point;
    Ok(outcome)
}

/// 留言板操作结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoardOutcome {
    /// 是否有线索因此上板/取下。
    pub changed: bool,
    /// 本次上板的线索数（取回时恒 0）。
    pub count: usize,
}

/// 放置线索到留言板（board[阵营] = clueId，库存里 inUse=1）。
pub fn put_clue_to_the_board(
    state: &mut PlayerState,
    clue_id: &str,
) -> Result<BoardOutcome, RuleError> {
    let mut outcome = BoardOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    let Some(index) = find_clue(&own, clue_id) else {
        return Ok(outcome);
    };
    let Some(ty) = own[index].get("type").and_then(Value::as_str) else {
        return Ok(outcome);
    };
    let ty = ty.to_string();
    own[index]["inUse"] = json!(1);
    let mut board = board_of(&room);
    board[&ty] = Value::String(clue_id.to_string());
    room["ownStock"] = Value::Array(own);
    room["board"] = board;
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)?;
    outcome.changed = true;
    outcome.count = 1;
    Ok(outcome)
}

/// 快捷置入只填空槽；同一阵营优先使用到期最早的已持有线索。
pub fn put_clue_to_the_board_auto(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> Result<BoardOutcome, RuleError> {
    let mut outcome = BoardOutcome::default();
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    let mut board = board_of(&room);
    for faction in &constants.factions {
        if board.get(faction).and_then(Value::as_str).is_some_and(|id| !id.is_empty()) {
            continue;
        }
        let Some((_, index)) = own.iter().enumerate().filter_map(|(index, clue)| {
            if clue.get("type").and_then(Value::as_str) != Some(faction.as_str())
                || clue.get("id").and_then(Value::as_str).is_none_or(str::is_empty)
                || clue.get("inUse").and_then(Value::as_i64).unwrap_or(0) != 0
            {
                return None;
            }
            let expires = clue.get("ts").and_then(Value::as_i64).unwrap_or(i64::MAX);
            (expires > now).then_some((expires, index))
        }).min() else {
            continue;
        };
        board[faction] = own[index]["id"].clone();
        own[index]["inUse"] = json!(1);
        outcome.count += 1;
    }
    if outcome.count == 0 {
        return Ok(outcome);
    }
    room["ownStock"] = Value::Array(own);
    room["board"] = board;
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)?;
    outcome.changed = true;
    Ok(outcome)
}

/// 从留言板取回线索（board 删除条目，库存里 inUse=0）。
pub fn take_clue_from_board(state: &mut PlayerState, ty: &str) -> Result<BoardOutcome, RuleError> {
    let mut outcome = BoardOutcome::default();
    if ty.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut board = board_of(&room);
    let Some(map) = board.as_object_mut() else {
        return Ok(outcome);
    };
    let Some(clue_id) = map.remove(ty).and_then(|v| v.as_str().map(str::to_string)) else {
        return Ok(outcome);
    };
    room["board"] = board;
    for key in ["ownStock", "receiveStock"] {
        let mut list = array_of(&room, key);
        let mut touched = false;
        if let Some(index) = find_clue(&list, &clue_id) {
            list[index]["inUse"] = json!(0);
            touched = true;
        }
        if touched {
            room[key] = Value::Array(list);
        }
    }
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)?;
    outcome.changed = true;
    Ok(outcome)
}

/// 删除线索结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeleteClueOutcome {
    /// 是否真的删掉了一条线索。
    pub deleted: bool,
    /// 删除后的社交点（日志用）。
    pub social_point: i64,
}

/// 删除自己持有的线索（回收信用 + 清理留言板孤儿条目）。
pub fn delete_own_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_id: &str,
) -> Result<DeleteClueOutcome, RuleError> {
    let mut outcome = DeleteClueOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let own = array_of(&room, "ownStock");
    if find_clue(&own, clue_id).is_none() {
        return Ok(outcome);
    }
    let kept: Vec<Value> = own
        .into_iter()
        .filter(|clue| clue.get("id").and_then(Value::as_str) != Some(clue_id))
        .collect();
    room["ownStock"] = Value::Array(kept);
    clear_board_entry(&mut room, clue_id);
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, constants.recycle_bonus)?;
    refresh_clue_flag(state, &room)?;
    outcome.deleted = true;
    outcome.social_point = social_point;
    Ok(outcome)
}

/// 删除接收到的线索（清理留言板孤儿条目）。
pub fn delete_receive_clue(
    state: &mut PlayerState,
    clue_id: &str,
) -> Result<DeleteClueOutcome, RuleError> {
    let mut outcome = DeleteClueOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let receive = array_of(&room, "receiveStock");
    if find_clue(&receive, clue_id).is_none() {
        return Ok(outcome);
    }
    let kept: Vec<Value> = receive
        .into_iter()
        .filter(|clue| clue.get("id").and_then(Value::as_str) != Some(clue_id))
        .collect();
    room["receiveStock"] = Value::Array(kept);
    clear_board_entry(&mut room, clue_id);
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)?;
    outcome.deleted = true;
    Ok(outcome)
}

/// 清理会客室库存里的过期线索（返回移除数量）。
///
/// - 无 ts 的历史线索补写 ts = now + expiry（进入过期机制）；
/// - 已过期线索移除，上板线索同步清理留言板条目；
/// - 最后清掉留言板里指向不存在线索的孤儿条目。
fn purge_expired(room: &mut Value, constants: &ClueConstants, now: i64) -> usize {
    let mut removed = 0usize;
    let expiry = constants.expiry_seconds();
    let board_snapshot = board_of(room);
    for key in ["ownStock", "receiveStock"] {
        let list = array_of(room, key);
        if list.is_empty() {
            continue;
        }
        let mut kept = Vec::with_capacity(list.len());
        for mut clue in list {
            let ts = clue.get("ts").and_then(Value::as_i64);
            match ts {
                None => {
                    clue["ts"] = json!(now.saturating_add(expiry));
                    kept.push(clue);
                }
                Some(ts) if ts > now => kept.push(clue),
                Some(_) => {
                    if clue.get("inUse").and_then(Value::as_i64) == Some(1) {
                        if let Some(id) = clue.get("id").and_then(Value::as_str) {
                            clear_board_entry(room, id);
                        }
                    }
                    removed += 1;
                }
            }
        }
        room[key] = Value::Array(kept);
    }
    // 防御：清掉留言板上指向已不存在线索的孤儿条目
    let alive: Vec<String> = ["ownStock", "receiveStock"]
        .iter()
        .flat_map(|key| array_of(room, key))
        .filter_map(|clue| clue.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut board = board_of(room);
    let mut changed = false;
    if let Some(map) = board.as_object_mut() {
        let dead: Vec<String> = map
            .iter()
            .filter(|(_, id)| {
                id.as_str()
                    .map(|id| !alive.iter().any(|alive| alive == id))
                    .unwrap_or(false)
            })
            .map(|(ty, _)| ty.clone())
            .collect();
        for ty in dead {
            map.remove(&ty);
            changed = true;
        }
    }
    if changed || board_snapshot != board {
        room["board"] = board;
    }
    removed
}

/// 线索盒结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClueBoxOutcome {
    /// 供接收页使用的候领取线索（响应 box 字段）。
    pub boxed: Vec<Value>,
    /// 本次清理掉的过期线索数。
    pub purged: usize,
}

/// 获取待领取线索盒；保留既有的过期清理，不搬移任何库存。
pub fn get_clue_box(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> Result<ClueBoxOutcome, RuleError> {
    let mut outcome = ClueBoxOutcome::default();
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    outcome.purged = purge_expired(&mut room, constants, now);
    commit_room(state, &slot_id, &old, &room)?;
    if outcome.purged > 0 {
        refresh_clue_flag(state, &room)?;
    }
    // 旧档的 receiveStock 仍混合待收和裸记录。只排除明确不待领的条目，
    // 不能将未分类的有效记录凭来源或数量猜成已收。
    let placed: std::collections::BTreeSet<&str> = room
        .get("board")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|board| board.values().filter_map(Value::as_str))
        .collect();
    if let Some(receive) = room.get("receiveStock").and_then(Value::as_array) {
        outcome.boxed.extend(receive.iter().filter(|clue| {
            let in_use = clue.get("inUse").is_some_and(|flag| {
                flag.as_i64().is_some_and(|value| value != 0) || flag.as_bool() == Some(true)
            });
            !in_use
                && !clue.get("id").and_then(Value::as_str).is_some_and(|id| placed.contains(id))
        }).cloned());
    }
    Ok(outcome)
}

/// 会客室奖励结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeetingRewardOutcome {
    /// 本次发放的信用合计（0 = 无可领）。
    pub granted: i64,
}

/// 获取会客室奖励（socialReward.daily + search 一次性发放并清零）。
pub fn get_meetingroom_reward(state: &mut PlayerState) -> Result<MeetingRewardOutcome, RuleError> {
    let mut outcome = MeetingRewardOutcome::default();
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut granted = 0i64;
    if let Some(reward) = room.get("socialReward").and_then(Value::as_object) {
        for key in ["daily", "search"] {
            granted = granted.saturating_add(reward.get(key).and_then(Value::as_i64).unwrap_or(0));
        }
    }
    if granted <= 0 {
        return Ok(outcome);
    }
    room["socialReward"] = json!({ "daily": 0, "search": 0 });
    // 新分享的发起者奖励由 shareReward 独立结算；领取普通产出信用不能清掉其到期红点。
    // 无本服会话标记的旧状态保留原语义，确保历史 OP_CLUE 重放一致。
    let managed_share = room
        .get("infoShare")
        .and_then(|value| value.get("ts"))
        .and_then(Value::as_i64)
        .is_some_and(|deadline| {
            ext_get_i64(state, &["meetingBoard", "infoShare", "deadline"]) == Some(deadline)
        });
    if !managed_share
        && room
            .get("infoShare")
            .map(|v| v.is_object())
            .unwrap_or(false)
    {
        room["infoShare"]["reward"] = json!(0);
    }
    commit_room(state, &slot_id, &old, &room)?;
    add_social_point(state, granted)?;
    outcome.granted = granted;
    Ok(outcome)
}
