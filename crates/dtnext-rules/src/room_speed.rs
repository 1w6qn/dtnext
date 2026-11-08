//! 房间生产系数投影（`rooms.<room>.<slot>.buff.speed` / POWER 的 `buff.laborSpeed`）。
//!
//! 官方服务端把「房间内干员技能提供的生产效率」算好后下发，客户端据此显示效率；此前本端从不写这两个
//! 字段，换班后客户端显示的生产效率会停留在种子存档的时刻。本模块按官方存档反推出的口径重算：
//!
//! `speed = Σ(每个在岗干员的同组最高百分比) + 房间基础系数`
//! - 同组取最高：同一干员的多个同族技能（如 `manu_prod_spd[001]` 与 `[011]`）只取最高一档；
//! - 基础系数读内容包 building_data：MANUFACTURE/TRADING 每名在岗干员各加 BasicSpeedBuff（官方 0.01，
//!   真实存档 3 人制造站 = 0.03）；POWER/HIRE/TRAINING 每间房只在有在岗时加一次 BasicSpeedBuff（官方 0.05，
//!   真实存档训练室 2 人仍是 0.05）。探针实证：把基础系数置 0 后，贸易 slot_14 技能和 0.90、官方 0.93（3 人×0.01），
//!   训练 slot_13 技能和 0.60、官方 0.65（一次 0.05）——「所有房间都乘在岗人数」是审计的误读。
//! - POWER 的字段名是 `laborSpeed`（无人机充能速度），其余房间是 `speed`。
//!
//! **计数型技能**（描述含「每…间/条/名/个/级/点」的百分比）按族求值：
//! - 资源点消费（`每 N 点/个/瓶 <$cc.bd_x> … +M%`）→ `floor(池 / N) × M%`（真实存档制造站 slot_25：
//!   64 个工程机器人 / 16 × 5% = +20%）；
//! - 宿舍等级（`每间宿舍每级 +M%`）→ `M% × 全宿舍等级和`（真实存档贸易站 slot_24：4 间 L5 × 2% = +40%）；
//! - 赤金生产线（`trade_ord_spd&gold`）→ `基础 + M% × floor(生产线数 / K)`。生产线数 = 正在生产赤金的制造站数
//!   （配方 `BuffType == "M_GOLD"`）+ 本贸易站干员的产线提供技能（`trade_ord_line_durin`：按基建内在岗杜林族
//!   干员数、`最多 N 名` 封顶）。真实存档 slot_6 的 0.48 = 3 间赤金制造站 + 至简（杜林族）在制造站 ⇒ 4 条：
//!   冰酿 0.20 + 图耶 0.20 + 绮良 0.05 + 基础 0.03。
//!
//! - 设施数量（`manu_prod_spd&power` / `&manu` / `&trade`）→ `floor(设施数 / 步长) × M%`：发电站、贸易站按全基建
//!   房间数计，`&manu` 按当前房间在岗人数计。这部分官方单独放进 `buff.sSpeed`（不参与归零），房间 speed
//!   仍包含它（真实存档制造站 slot_5：3 间发电站 ⇒ weedy 0.45 + zumama 0.15 + pasngr 0.15 = sSpeed 0.75，speed 0.78）。
//!
//! **归零技能**（「当前制造站内其他干员提供的生产力全部归零（不包含根据设施数量提供加成的生产力）」）：
//! 非持有者的普通生产力（含资源点/宿舍等级/赤金产线计数）清零，设施数量类保留；同时把
//! `buff.flag.ignoreGlobalSpeed` 置 1，技能撤离后归零。
//!
//! **fail-safe**：其余无法求值的计数/条件族（训练室每级、干员/技能名计数、仓库容量/心情落差、MEETING 线索
//! 速度未确认）整间跳过，保留官方下发的值——宁可显示旧值，也不写一个可能算错的值。
use std::collections::HashMap;

use serde_json::Value;

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::mood::{active_buffs, buff_group_key, parse_percent_values, ActiveBuff, MAX_AP};
use crate::RuleError;

/// 房间类型 -> (buff 字段名, 速度技能族前缀列表, 基础系数)。
///
/// 制造站有两族：通用生产力（`manu_prod_spd*`）与配方类型生产力（`manu_formula_spd*`，
/// 如「贵金属类配方 +30%」）——官方下发值把后者也计入房间 speed（真实存档 slot_25 的
/// 0.78 = 0.30 + 0.25 + 工程机器人 0.20 + 基础 0.03）。
/// (房间类型, buff 字段, 速度技能族前缀, 缺省基础系数, 是否按在岗人数相乘)。
///
/// 基础系数从 building_data 的对应房间 bean 读 BasicSpeedBuff；缺表/缺字段时用缺省值
/// （官方值：Manufact/Trading 0.01，Power/Hire/Training 0.05）。
const ROOM_SPEEDS: [(&str, &str, &[&str], f64, bool); 5] = [
    ("MANUFACTURE", "speed", &["manu_prod_spd", "manu_formula_spd"], 0.01, true),
    ("TRADING", "speed", &["trade_ord_spd", "trade_ord_line"], 0.01, true),
    ("POWER", "laborSpeed", &["power_rec_spd"], 0.05, false),
    ("HIRE", "speed", &["hire_spd"], 0.05, false),
    ("TRAINING", "speed", &["train_spd"], 0.05, false),
];

/// 房间类型 -> building_data 里的房间 bean 字段名。
fn room_bean(room: &str) -> Option<&'static str> {
    Some(match room {
        "MANUFACTURE" => "ManufactData",
        "TRADING" => "TradingData",
        "POWER" => "PowerData",
        "HIRE" => "HireData",
        "TRAINING" => "TrainingData",
        _ => return None,
    })
}

/// 读内容包 building_data.<Room>Data.BasicSpeedBuff（每名/每间的基础效率）。
fn basic_speed_buff(package: &Package, room: &str) -> Option<f64> {
    use crate::trading::BUILDING_TABLE;
    const BUILDING_ROOT_CLASS: &str = "clz_Torappu_BuildingData";
    let root = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?;
    let bean = room_bean(room)?;
    root.table(bean)?.f32("BasicSpeedBuff").map(f64::from)
}

/// 判定「计数型/条件型」描述：百分比依赖房间数/生产线/干员数/等级/资源点。
fn count_based(description: &str) -> bool {
    if !description.contains("每") {
        return false;
    }
    ["间", "条", "名", "个", "级", "点"]
        .iter()
        .any(|needle| description.contains(needle))
}

/// 资源点消费：`每 N 点/个/瓶 <$cc.bd_x> … +M%` → `floor(池 / N) × M%`。
///
/// 与参考实现 `resource-points.ts#resourcePointScaledBonus` 同口径：步长可写成 `<@cc.vup>N</>` 或裸数字，
/// 单位（点/个/瓶/层）可省略，百分比取标签之后 40 个字符内的第一个 `%` 数值。
fn resource_scaled_bonus(description: &str, pool: &HashMap<String, i64>) -> Option<f64> {
    let start = description.find("每")?;
    let mut rest = &description[start + "每".len()..];
    rest = rest.strip_prefix("有").unwrap_or(rest);
    rest = rest.trim_start();
    let (step, after_step) = if let Some(after) = rest.strip_prefix("<@cc.vup>") {
        let end = after.find("</>")?;
        let step = after[..end].trim().parse::<f64>().ok()?;
        (step, &after[end + "</>".len()..])
    } else {
        let digits: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
            .collect();
        if digits.is_empty() {
            return None;
        }
        (digits.parse::<f64>().ok()?, &rest[digits.len()..])
    };
    if step <= 0.0 {
        return None;
    }
    let tag_pos = after_step.find("<$cc.bd_")?;
    let tag_start = tag_pos + "<$cc.".len();
    let tag_close = after_step[tag_start..].find(">")? + tag_start;
    let tag = &after_step[tag_start..tag_close];
    let tail: String = after_step[tag_close..].chars().take(40).collect();
    let percent = parse_percent_values(&tail).into_iter().next()?;
    let points = pool.get(tag).copied().unwrap_or(0).max(0) as f64;
    if points <= 0.0 {
        return Some(0.0);
    }
    Some((points / step).floor() * percent)
}

/// 计数型技能的取值：返回 `None` 表示本族无法求值（整间跳过）。
fn count_scaled_value(
    description: &str,
    pool: &HashMap<String, i64>,
    dorm_level_total: i64,
    gold_lines: Option<i64>,
) -> Option<f64> {
    if description.contains("每间宿舍每级") {
        let percent = parse_percent_values(description).into_iter().next()?;
        return Some(percent * dorm_level_total as f64);
    }
    if description.contains("赤金生产线") {
        // 不知道产线数就不猜：整间跳过，保留官方值。
        return Some(gold_line_value(description, gold_lines?));
    }
    resource_scaled_bonus(description, pool)
}

/// 从 `building.roomSlots` 读 (槽位, 房间类型, 等级, 在岗实例) 列表。
fn room_slots_of(state: &mut PlayerState) -> Vec<(String, String, i64, Vec<i64>)> {
    let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(slot_ids.len());
    for slot in slot_ids {
        let Some(room_type) = state.get_str(&["building", "roomSlots", &slot, "roomId"]) else {
            continue;
        };
        let level = state
            .get_i64(&["building", "roomSlots", &slot, "level"])
            .unwrap_or(1);
        let members = state
            .get(&["building", "roomSlots", &slot, "charInstIds"])
            .and_then(|value| {
                value.as_array().map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_i64())
                        .filter(|inst| *inst > 0)
                        .collect::<Vec<i64>>()
                })
            })
            .unwrap_or_default();
        out.push((slot, room_type, level, members));
    }
    out
}

/// 全宿舍等级和（`每间宿舍每级 +M%` 口径；官方对空宿舍也计等级）。
fn dorm_level_total(slots: &[(String, String, i64, Vec<i64>)]) -> i64 {
    slots
        .iter()
        .filter(|(_, room_type, _, _)| room_type == "DORMITORY")
        .map(|(_, _, level, _)| *level)
        .sum()
}

/// 取 `anchor` 之后第一个数字（描述里的数值常被包成 `<@cc.kw>4</>`）。
fn number_after(text: &str, anchor: &str) -> Option<i64> {
    let start = text.find(anchor)? + anchor.len();
    let rest = &text[start..];
    let first = rest.find(|ch: char| ch.is_ascii_digit())?;
    let digits: String = rest[first..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse::<i64>().ok()
}

/// `idx` 之前最后一个带 `%` 的数值（小数）；描述里常写成「基础 +5%，每…额外 +15%」。
fn percent_before(description: &str, idx: usize) -> f64 {
    parse_percent_values(&description[..idx])
        .last()
        .copied()
        .unwrap_or(0.0)
}

/// `idx` 之后第一个带 `%` 的数值（小数）。
fn percent_after(description: &str, idx: usize) -> Option<f64> {
    parse_percent_values(&description[idx..]).into_iter().next()
}

/// 赤金生产线族的取值：`基础 + M% × floor(生产线数 / K)`。
///
/// 产线提供者（描述含「额外提供 N 条」，如绮良）只计固定加成部分：官方下发的 speed 不把
/// 提供者自己加出来的产线反馈进计数（真实存档 slot_6 的 0.48 = 4 条口径，而非 6 条）。
fn gold_line_value(description: &str, gold_lines: i64) -> f64 {
    let Some(anchor) = description.find("赤金生产线") else {
        return 0.0;
    };
    let before = percent_before(description, anchor);
    if description.contains("额外提供") {
        return before;
    }
    let Some(percent) = percent_after(description, anchor) else {
        // 纯提供者（「每 N 名…提供 K 条」）不直接加生产效率。
        return before;
    };
    let step = number_after(description, "每有").unwrap_or(1).max(1) as i64;
    before + percent * ((gold_lines / step) as f64)
}

/// 制造配方 → 配方类型（`BuffType`，如 `M_GOLD` = 赤金）。
fn formula_buff_type(package: &Package, formula_id: &str) -> Option<String> {
    package
        .record("building_data", "ManufactFormulas", formula_id)
        .and_then(|record| record.str("BuffType").map(str::to_string))
}

/// 正在生产赤金的制造站数（官方「赤金生产线」的基础口径）。
fn gold_line_base(
    state: &mut PlayerState,
    package: &Package,
    slots: &[(String, String, i64, Vec<i64>)],
) -> i64 {
    let mut lines = 0;
    for (slot, room_type, _, _) in slots {
        if room_type != "MANUFACTURE" {
            continue;
        }
        let Some(formula_id) = state.get_str(&["building", "rooms", "MANUFACTURE", slot, "formulaId"])
        else {
            continue;
        };
        if formula_buff_type(package, &formula_id).as_deref() == Some("M_GOLD") {
            lines += 1;
        }
    }
    lines
}

/// 官方术语（`gamedata_const.TermDescriptionDict`）名单里的干员显示名。
pub(crate) fn term_member_names(package: &Package, term_id: &str) -> Vec<String> {
    let Some(record) = package.record("gamedata_const", "TermDescriptionDict", term_id) else {
        return Vec::new();
    };
    record
        .str("Description")
        .unwrap_or_default()
        .lines()
        .skip(1)
        .flat_map(|line| line.split(['、', '，', ',']))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// 基建内在岗（`building.roomSlots` 的干员）里属于该术语名单的人数。
fn stationed_term_count(
    char_ids: &HashMap<i64, String>,
    package: &Package,
    term_id: &str,
) -> i64 {
    let names = term_member_names(package, term_id);
    if names.is_empty() {
        return 0;
    }
    char_ids
        .values()
        .filter(|char_id| {
            package
                .record("character_table", "Characters", char_id)
                .and_then(|record| record.str("Name"))
                .is_some_and(|name| names.iter().any(|candidate| candidate == name))
        })
        .count() as i64
}

/// 杜林族术语（`trade_ord_line_durin` 的计数口径）。
const DURIN_TERM: &str = "cc.tag.durin";

/// 本贸易站干员的产线提供技能额外提供的赤金生产线数。
fn durin_provider_lines(buffs: &[ActiveBuff], durin_count: i64) -> i64 {
    if durin_count <= 0 {
        return 0;
    }
    let mut lines = 0;
    for buff in buffs
        .iter()
        .filter(|buff| buff.buff_id.starts_with("trade_ord_line_durin"))
    {
        let cap = number_after(&buff.description, "最多").unwrap_or(4).max(0);
        let per = number_after(&buff.description, "提供").unwrap_or(1).max(0);
        lines += durin_count.min(cap) * per;
    }
    lines
}

/// 赤金生产线上下文：基础（赤金制造站数）+ 本基建在岗杜林族人数（产线提供技能的分母）。
struct GoldContext {
    base: i64,
    durin: i64,
}

fn gold_context(
    state: &mut PlayerState,
    package: &Package,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
) -> GoldContext {
    // 没有产线提供技能时不必解析术语名单（省掉逐干员读角色表）。
    let has_provider = slots.iter().any(|(_, room_type, _, members)| {
        room_type == "TRADING"
            && members.iter().any(|inst| {
                active.get(inst).is_some_and(|buffs| {
                    buffs
                        .iter()
                        .any(|buff| buff.buff_id.starts_with("trade_ord_line_durin"))
                })
            })
    });
    GoldContext {
        base: gold_line_base(state, package, slots),
        durin: if has_provider {
            stationed_term_count(char_ids, package, DURIN_TERM)
        } else {
            0
        },
    }
}
/// 设施数量类技能族（`manu_prod_spd&power` / `&manu` / `&trade`）：官方把这些单独算进 `buff.sSpeed`，
/// 且「其他干员提供的生产力全部归零」不影响这部分（技能描述括号里明确排除了「根据设施数量提供加成的生产力」）。
fn facility_family(buff_id: &str) -> bool {
    buff_id.starts_with("manu_prod_spd&power")
        || buff_id.starts_with("manu_prod_spd&manu")
        || buff_id.starts_with("manu_prod_spd&trade")
}

/// 设施计数上下文（全基建口径）。
struct FacilityCounts {
    power: i64,
    trading: i64,
    members: i64,
}

/// 「每 N 个…」的步长：只在「每 / 每有 / 每个」之后紧邻处取数，避免把句末的百分比数值当成步长。
fn count_step(description: &str) -> i64 {
    let Some(start) = description.find('每') else {
        return 1;
    };
    let mut rest = &description[start + '每'.len_utf8()..];
    rest = rest.strip_prefix('有').unwrap_or(rest);
    rest = rest.strip_prefix('个').unwrap_or(rest);
    rest = rest.trim_start();
    if let Some(after) = rest.strip_prefix("<@cc.vup>") {
        if let Some(end) = after.find("</>") {
            if let Ok(step) = after[..end].trim().parse::<i64>() {
                return step.max(1);
            }
        }
        return 1;
    }
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse::<i64>().map(|step| step.max(1)).unwrap_or(1)
}

/// 设施数量类技能的取值；`None` 表示判断不出设施口径（整间跳过，保留官方值）。
fn facility_count_value(description: &str, counts: &FacilityCounts) -> Option<f64> {
    let (count, anchor) = if let Some(pos) = description.find("发电站") {
        (counts.power, pos)
    } else if let Some(pos) = description.find("贸易站") {
        (counts.trading, pos)
    } else if let Some(pos) = description.find("当前制造站内") {
        (counts.members, pos)
    } else {
        return None;
    };
    let percent = percent_after(description, anchor)?;
    let step = count_step(description).max(1);
    Some((count / step).max(0) as f64 * percent)
}

/// 「当前制造站内其他干员提供的生产力全部归零」类技能。
fn zeroes_others(description: &str) -> bool {
    description.contains("其他干员") && description.contains("归零")
}

/// 单个房间的生产系数拆分。
struct RoomSpeed {
    /// 官方 `buff.speed`（`buff.laborSpeed`）的值：基础系数 + 普通生产力 + 设施数量类生产力。
    speed: f64,
    /// 官方 `buff.sSpeed`：只含设施数量类生产力（真实存档 MANUFACTURE slot_5 的 0.75）。
    s_speed: f64,
    /// 本房间是否有「其他干员生产力归零」类技能（对应官方 `flag.ignoreGlobalSpeed = 1`）。
    zeroing: bool,
}

/// 四舍五入到 4 位小数（官方数值只有 4 位，写入前取整避免浮点尾巴）。
fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// 某个成员在本房间的速度技能贡献：`(设施数量类, 普通类)`，各自按同组取最高后求和。
fn member_speed_contributions(
    buffs: &[ActiveBuff],
    families: &[&str],
    counts: &FacilityCounts,
    pool: &HashMap<String, i64>,
    dorm_levels: i64,
    room_gold: Option<i64>,
) -> Option<(f64, f64)> {
    let mut best_facility: HashMap<String, f64> = HashMap::new();
    let mut best_normal: HashMap<String, f64> = HashMap::new();
    for buff in buffs
        .iter()
        .filter(|buff| families.iter().any(|family| buff.buff_id.starts_with(family)))
    {
        let facility = facility_family(&buff.buff_id);
        let value = if facility {
            facility_count_value(&buff.description, counts)?
        } else if count_based(&buff.description) {
            count_scaled_value(&buff.description, pool, dorm_levels, room_gold)?
        } else {
            parse_percent_values(&buff.description).iter().sum()
        };
        let group = buff_group_key(&buff.buff_id).to_string();
        let best = if facility {
            best_facility.entry(group).or_insert(0.0)
        } else {
            best_normal.entry(group).or_insert(0.0)
        };
        if value > *best {
            *best = value;
        }
    }
    Some((
        best_facility.values().sum::<f64>(),
        best_normal.values().sum::<f64>(),
    ))
}

/// 单个房间的生产系数；`None` 表示出现无法求值的技能族或缺少技能数据（整间跳过）。
fn speed_from_active(
    members: &[i64],
    families: &[&str],
    base: f64,
    active: &HashMap<i64, Vec<ActiveBuff>>,
    pool: &HashMap<String, i64>,
    dorm_levels: i64,
    room_gold: Option<i64>,
    facility: &FacilityCounts,
) -> Option<RoomSpeed> {
    // 第一遍：先确认房间里有没有归零技能（它会影响所有非持有者的普通生产力）。
    let mut zeroing = false;
    let mut zeroers: Vec<bool> = Vec::with_capacity(members.len());
    for inst in members {
        let buffs = active.get(inst)?;
        let is_zeroer = buffs.iter().any(|buff| {
            families.iter().any(|family| buff.buff_id.starts_with(family))
                && zeroes_others(&buff.description)
        });
        zeroing |= is_zeroer;
        zeroers.push(is_zeroer);
    }

    // 第二遍：按成员累加。归零技能只抹掉「其他干员」的普通生产力，设施数量类不受影响。
    let mut facility_total = 0.0;
    let mut normal_total = 0.0;
    for (index, inst) in members.iter().enumerate() {
        let buffs = active.get(inst)?;
        let (facility_value, normal_value) =
            member_speed_contributions(buffs, families, facility, pool, dorm_levels, room_gold)?;
        facility_total += facility_value;
        if !zeroing || zeroers[index] {
            normal_total += normal_value;
        }
    }
    Some(RoomSpeed {
        speed: round4(base + normal_total + facility_total),
        s_speed: round4(facility_total),
        zeroing,
    })
}

/// 换班热路径入口：复用 `recompute_char_scales` 已经解析好的在岗干员与激活技能，
/// 避免为投影再解析一遍 `troop.chars` / 技能表。`pool` 是资源点消费端的输入（全基建口径）。
pub(crate) fn write_from_active(
    state: &mut PlayerState,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    pool: &HashMap<String, i64>,
    package: Option<&Package>,
    char_ids: &HashMap<i64, String>,
) -> Result<usize, RuleError> {
    let dorm_levels = dorm_level_total(slots);
    let gold = package.map(|package| gold_context(state, package, slots, active, char_ids));
    let power_rooms = slots
        .iter()
        .filter(|(_, room_type, _, _)| room_type == "POWER")
        .count() as i64;
    let trading_rooms = slots
        .iter()
        .filter(|(_, room_type, _, _)| room_type == "TRADING")
        .count() as i64;
    let mut written = 0;
    for (room, field, families, default_base, per_member) in ROOM_SPEEDS {
        let Some(room_slots) = state.object_keys(&["building", "rooms", room]) else {
            continue;
        };
        for slot in room_slots {
            let members: &[i64] = slots
                .iter()
                .find(|(slot_id, room_type, _, _)| slot_id == &slot && room_type == room)
                .map(|(_, _, _, members)| members.as_slice())
                .unwrap_or(&[]);
            if members.is_empty() {
                continue;
            }
            // 基础系数：制造/贸易按在岗人数各加一次，其余房间每间只加一次（有在岗才加）。
            let basic = package
                .and_then(|package| basic_speed_buff(package, room))
                .unwrap_or(default_base);
            let base = if per_member {
                basic * members.len() as f64
            } else {
                basic
            };
            let room_gold = gold.as_ref().map(|gold| {
                gold.base
                    + members
                        .iter()
                        .filter_map(|inst| active.get(inst))
                        .map(|buffs| durin_provider_lines(buffs, gold.durin))
                        .sum::<i64>()
            });
            let facility = FacilityCounts {
                power: power_rooms,
                trading: trading_rooms,
                members: members.len() as i64,
            };
            let Some(outcome) = speed_from_active(
                members,
                families,
                base,
                active,
                pool,
                dorm_levels,
                room_gold,
                &facility,
            ) else {
                continue;
            };
            let current = state
                .get(&["building", "rooms", room, &slot, "buff", field])
                .and_then(|value| value.as_f64());
            let speed_changed = match current {
                Some(current) => (current - outcome.speed).abs() > 1e-9,
                None => true,
            };
            if speed_changed {
                state.set_value(
                    &["building", "rooms", room, &slot, "buff", field],
                    Value::from(outcome.speed),
                )?;
                written += 1;
            }
            if room == "MANUFACTURE" {
                // 官方把设施数量类生产力单独放在 sSpeed，并把归零状态放在 flag.ignoreGlobalSpeed。
                let s_speed = state
                    .get(&["building", "rooms", room, &slot, "buff", "sSpeed"])
                    .and_then(|value| value.as_f64());
                if s_speed.is_some_and(|current| (current - outcome.s_speed).abs() > 1e-9) {
                    state.set_value(
                        &["building", "rooms", room, &slot, "buff", "sSpeed"],
                        Value::from(outcome.s_speed),
                    )?;
                    written += 1;
                }
                let ignore = state
                    .get(&[
                        "building",
                        "rooms",
                        room,
                        &slot,
                        "buff",
                        "flag",
                        "ignoreGlobalSpeed",
                    ])
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0);
                let wanted = i64::from(outcome.zeroing);
                // 只在有归零技能时写 1，或在官方值为 1 而技能已不存在时写 0，避免把官方省略的键凭空造出来。
                if (wanted == 1 && ignore != 1) || (wanted == 0 && ignore == 1) {
                    state.set_value(
                        &[
                            "building",
                            "rooms",
                            room,
                            &slot,
                            "buff",
                            "flag",
                            "ignoreGlobalSpeed",
                        ],
                        Value::from(wanted),
                    )?;
                    written += 1;
                }
            }
        }
    }
    Ok(written)
}

/// 独立入口（测试/工具用）：自行解析在岗干员技能后重算所有产出房间的生产系数。
pub fn apply_room_speed_projection(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<usize, RuleError> {
    let Some(package) = package else {
        return Ok(0);
    };
    let slots = room_slots_of(state);
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    let mut char_ids: HashMap<i64, String> = HashMap::new();
    for (_, room, _, members) in &slots {
        for inst in members {
            if active.contains_key(inst) {
                continue;
            }
            let key = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", &key, "charId"]) else {
                continue;
            };
            let level = state
                .get_i64(&["troop", "chars", &key, "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", &key, "evolvePhase"])
                .unwrap_or(0);
            let ap = state
                .get_i64(&["building", "chars", &key, "ap"])
                .unwrap_or(MAX_AP);
            active.insert(
                *inst,
                active_buffs(package, &char_id, level, phase, room, ap <= 0),
            );
            char_ids.insert(*inst, char_id);
        }
    }
    let pool =
        crate::resource_points::resource_pool_from_active(state, &slots, &active, Some(package));
    write_from_active(state, &slots, &active, &pool, Some(package), &char_ids)
}
