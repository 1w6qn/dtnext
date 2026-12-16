//! 在岗干员产出写入所在房间的 buff.point（官服 MANUFACTURE.slot_25 有 64 个工程机器人）。
//! 产出和使用可能跨房间，故全基建汇总后按无环依赖转化，转化不扣源资源。
//! 中枢与中枢外的派系计数分开，避免重复。具体加成由使用资源的设施计算。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::RuleError;
use crate::building_skills::{active_buffs_with_slot_selection, ActiveBuff};
use crate::mood::{read_building_ap, MAX_AP, MOOD_AP_PER_POINT};
use crate::room_speed::room_slots_of;

const LOCAL_DORM_POINTS: &[&str] = &["building", "localDormPointsSince"];
const FACILITY_LEVEL_SCOPE: &[&str] = &["building", "facilityLevelScopeSince"];

pub fn facility_level_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, FACILITY_LEVEL_SCOPE).is_some()
}

pub fn enable_facility_level_scope(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !facility_level_scope_enabled(state) {
        crate::ext::ext_set_i64(state, FACILITY_LEVEL_SCOPE, now)?;
    }
    Ok(())
}

pub fn local_dorm_points_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, LOCAL_DORM_POINTS).is_some()
}

pub fn enable_local_dorm_points(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, LOCAL_DORM_POINTS, now)?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct DormRoom {
    level: i64,
    occupants: i64,
}

/// 资源点产出上下文（数值口径，不含持有者个人状态）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResourcePointCtx {
    /// 基建内宿舍在岗干员总数；「该宿舍」在新 WAL 单独按房间计算。
    pub dorm_occupants: i64,
    /// 有人宿舍等级之和，保留给历史「当前宿舍」规则重放。
    pub dorm_level_sum: i64,
    /// 除通道/电梯外每间设施等级之和（`manu_constrLv` 工程机器人口径）。
    pub facility_level_sum: i64,
    /// 控制中枢内每个派系术语的命中人数（`中枢内每有 N 名<派系>干员` 口径）。
    pub control_factions: HashMap<String, i64>,
    /// 控制中枢以外在岗干员里的派系术语命中人数（`每有 N 名<派系>干员` 口径）。
    pub external_factions: HashMap<String, i64>,
    /// 宿舍与活动室以外的工作设施里，每个术语（`<$cc.g.X>`/`<$cc.tag.X>`）的命中人数（未封顶）。
    pub work_tag_counts: HashMap<String, i64>,
    /// 不含初始位的额外招募位数（= 办公室 HIRE 房间等级；未建造办公室为 0）。
    pub extra_recruit_slots: i64,
}

/// 从 (槽位, 房间类型, 等级, 在岗实例) 列表汇总产出口径三个计数。
fn ctx_from_slots(
    slots: &[(String, String, i64, Vec<i64>)],
    exclude_private_facility_level: bool,
) -> ResourcePointCtx {
    let mut ctx = ResourcePointCtx::default();
    for (_, room_type, level, members) in slots {
        if room_type != "CORRIDOR"
            && room_type != "ELEVATOR"
            && (!exclude_private_facility_level || room_type != "PRIVATE")
        {
            ctx.facility_level_sum += *level;
        }
        if room_type == "DORMITORY" && !members.is_empty() {
            ctx.dorm_occupants += members.len() as i64;
            ctx.dorm_level_sum += *level;
        }
        if room_type == "HIRE" {
            ctx.extra_recruit_slots = ctx.extra_recruit_slots.max((*level).max(0));
        }
    }
    ctx
}

/// 不含初始位的额外招募位数：办公室等级。
///
/// 招募位技能（宿舍恢复、会客室线索速度、办公室联络速度、资源点产出）共用这一口径；
/// 多间办公室只可能来自异常存档，取最高等级而不是累加，避免重复计算同一组招募位。
pub(crate) fn extra_recruit_slots(slots: &[(String, String, i64, Vec<i64>)]) -> i64 {
    slots
        .iter()
        .filter(|(_, room_type, _, _)| room_type == "HIRE")
        .map(|(_, _, level, _)| (*level).max(0))
        .max()
        .unwrap_or(0)
}

/// 从 `building.roomSlots` 直接读取额外招募位数（供不带完整房间列表的规则入口复用）。
pub(crate) fn extra_recruit_slots_from_state(state: &mut PlayerState) -> i64 {
    let Some(slot_keys) = state.object_keys(&["building", "roomSlots"]) else {
        return 0;
    };
    let mut best = 0_i64;
    for slot_id in slot_keys {
        if state
            .get_str(&["building", "roomSlots", slot_id.as_str(), "roomId"])
            .as_deref()
            == Some("HIRE")
        {
            best = best.max(
                state
                    .get_i64(&["building", "roomSlots", slot_id.as_str(), "level"])
                    .unwrap_or(0)
                    .max(0),
            );
        }
    }
    best
}

/// 「每有 N 名…」的步长：N 既可能是富文本标签，也可能是纯数字（官方中枢技能用纯数字）。
fn step_after_phrase(text: &str, phrase: &str) -> Option<i64> {
    let pos = text.find(phrase)? + phrase.len();
    let rest = text[pos..].trim_start();
    let rest = rest.strip_prefix('有').unwrap_or(rest).trim_start();
    if rest.starts_with("<@cc.") {
        return parse_tag_number_at(rest, 0).map(|number| number.value as i64);
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<i64>().ok()
}

/// 「控制中枢内每有 N 名<派系>干员」的派系术语（`<$cc.g.R6>` → `cc.g.R6`）。
fn control_faction_term(description: &str) -> Option<String> {
    let pos = description.find("中枢内每有")?;
    let rest = &description[pos..];
    let start = rest.find("<$cc.")? + "<$cc.".len();
    let end = rest[start..].find('>')?;
    let tag = &rest[start..start + end];
    // 派系标签只有 `g.`（阵营/队伍）与 `tag.`（术语表）两种。
    if tag.starts_with("g.") || tag.starts_with("tag.") {
        Some(format!("cc.{tag}"))
    } else {
        None
    }
}

/// `每有 N 名<$cc.g.X>` 资源点技能里的派系术语；控制中枢专用句式由 control_faction_term 处理。
fn external_faction_term(description: &str) -> Option<String> {
    if description.contains("中枢内每有") || description.contains("宿舍和活动室以外") {
        return None;
    }
    let pos = description.find("每有")?;
    let rest = &description[pos..];
    let start = rest.find("<$cc.")? + "<$cc.".len();
    let end = rest[start..].find('>')?;
    let tag = &rest[start..start + end];
    if tag.starts_with("g.") || tag.starts_with("tag.") {
        Some(format!("cc.{tag}"))
    } else {
        None
    }
}

/// 「宿舍和活动室以外的设施」技能里的术语（`每个<$cc.g.sui>` → `cc.g.sui`）。
fn work_facility_term(description: &str) -> Option<String> {
    let pos = description.find("宿舍和活动室以外")?;
    let head = &description[..pos];
    let start = head.rfind("<$cc.")? + "<$cc.".len();
    let end = head[start..].find('>')?;
    let tag = &head[start..start + end];
    if tag.starts_with("g.") || tag.starts_with("tag.") {
        Some(format!("cc.{tag}"))
    } else {
        None
    }
}

/// 只为激活技能提到的术语查名单及成员名称。
fn term_counts(
    state: &mut PlayerState,
    package: &Package,
    members: &[i64],
    terms: impl Iterator<Item = String>,
) -> HashMap<String, i64> {
    if members.is_empty() {
        return HashMap::new();
    }
    let terms: BTreeSet<_> = terms.collect();
    if terms.is_empty() {
        return HashMap::new();
    }
    let names: Vec<_> = members
        .iter()
        .filter_map(|inst| {
            let id = state.get_str(&["troop", "chars", &inst.to_string(), "charId"])?;
            super::skill_text::character_name(package, &id)
        })
        .collect();
    terms
        .into_iter()
        .filter_map(|term| {
            let roster = super::skill_text::term_member_names(package, &term);
            if roster.is_empty() {
                return None;
            }
            let count = names
                .iter()
                .filter(|&&name| roster.iter().any(|member| member == name))
                .count();
            Some((term, count as i64))
        })
        .collect()
}

fn ctx_from_active(
    state: &mut PlayerState,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
) -> ResourcePointCtx {
    let mut ctx = ctx_from_slots(slots, facility_level_scope_enabled(state));
    let Some(package) = package else {
        return ctx;
    };
    let mut control = Vec::new();
    let mut external = Vec::new();
    let mut work = Vec::new();
    for (_, room, _, occupants) in slots {
        if matches!(room.as_str(), "PRIVATE" | "CORRIDOR" | "ELEVATOR") {
            continue;
        }
        let members = occupants.iter().copied().filter(|inst| *inst > 0);
        if room == "CONTROL" {
            control.extend(members.clone());
        } else {
            external.extend(members.clone());
        }
        if room != "DORMITORY" {
            work.extend(members);
        }
    }
    let control_terms = control
        .iter()
        .filter_map(|inst| active.get(inst))
        .flatten()
        .filter_map(|buff| control_faction_term(&buff.description));
    let all_buffs = || active.values().flatten();
    ctx.control_factions = term_counts(state, package, &control, control_terms);
    ctx.external_factions = term_counts(
        state, package, &external,
        all_buffs().filter_map(|buff| external_faction_term(&buff.description)),
    );
    ctx.work_tag_counts = term_counts(
        state, package, &work,
        all_buffs().filter_map(|buff| work_facility_term(&buff.description)),
    );
    ctx
}

fn for_each_producer(
    state: &mut PlayerState,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
    mut visit: impl FnMut(&str, &str, &[ActiveBuff], HashMap<String, i64>),
) {
    let ctx = ctx_from_active(state, slots, active, package);
    let local = local_dorm_points_enabled(state);
    for (slot, room, level, members) in slots {
        let dorm = (local && room == "DORMITORY").then_some(DormRoom {
            level: *level,
            occupants: members.len() as i64,
        });
        for inst in members {
            let Some(buffs) = active.get(inst) else {
                continue;
            };
            let ap = read_building_ap(state, &inst.to_string()).unwrap_or(MAX_AP as f64);
            let points = produce_for_room(buffs, &ctx, Some(ap), dorm);
            visit(slot, room, buffs, points);
        }
    }
}

/// 热路径版本：复用已扫好的槽位与已解析激活技能，汇总全部在岗干员产出（含转化）。
pub fn resource_pool_from_active(
    state: &mut PlayerState,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
) -> Result<HashMap<String, i64>, RuleError> {
    let mut pool = HashMap::new();
    let mut rules = Vec::new();
    for_each_producer(state, slots, active, package, |_, _, buffs, points| {
        for (tag, value) in points {
            *pool.entry(tag).or_insert(0) += value;
        }
        rules.extend(transformation_rules(buffs));
    });
    apply_rules(&mut pool, &rules)?;
    pool.retain(|_, value| *value > 0);
    Ok(pool)
}

/// 固定布局和养成下放宽派驻冲突。该包资源产出随人数、等级单调不减，
/// 心情条件只有大于 12 和不超过 12 两档，转化不消耗源点数。
pub(crate) fn production_pool_ceiling(
    package: &Package,
    state: &mut PlayerState,
) -> Option<HashMap<String, i64>> {
    production_pool_with_control(package, state).map(|(pool, _)| pool)
}

/// 另记中枢直接产出的热情值，供制造速度界按实际可用席位扣除互斥的产出。
pub(crate) fn production_pool_with_control(
    package: &Package,
    state: &mut PlayerState,
) -> Option<(HashMap<String, i64>, BTreeMap<i64, i64>)> {
    production_pool_with_frozen_crew(package, state, &[])
}

/// Room-specific sources for a proved same-time roster prefix. Each fixed
/// operator may still contribute in its old room before being moved, and
/// old or newly chosen occupants may contribute with any allowed mood.
/// All transformations stay enabled, even beyond what the prefix can use.
pub(crate) fn production_pool_with_frozen_crew(
    package: &Package, state: &mut PlayerState, frozen: &[(String, Vec<i64>)],
) -> Option<(HashMap<String, i64>, BTreeMap<i64, i64>)> {
    if package.content_hash != "690cf02040c4e55c69f8e2d685cd838704074584d1dc94b48aa7594b85575ea3"
        || !local_dorm_points_enabled(state)
        || !facility_level_scope_enabled(state)
    {
        return None;
    }
    crate::accrue::building_clock(state)?;
    let slots = room_slots_of(state);
    // 缺失 roomId 的槽位在心情投影中仍可能计入设施等级。
    if slots.len() != state.object_len(&["building", "roomSlots"])? {
        return None;
    }
    let mut original_home = BTreeMap::new();
    let mut assigned_home = BTreeMap::new();
    let mut fixed_slots = BTreeSet::new();
    for (id, final_team) in frozen {
        let (_, kind, level, _) = slots.iter().find(|(slot, _, _, _)| slot == id)?;
        if !matches!(kind.as_str(), "MANUFACTURE" | "TRADING" | "CONTROL") || !fixed_slots.insert(id.as_str()) {
            return None;
        }
        if i64::try_from(final_team.len()).ok()? > crate::room::room_capacity(package, kind, *level)? { return None; }
        for &inst in final_team.iter().filter(|&&id| id > 0) {
            if assigned_home.insert(inst, kind.as_str()).is_some() { return None; }
        }
    }
    let room_fully_fixed = |kind: &str| slots.iter().filter(|(_, room, _, _)| room == kind)
        .all(|(slot, _, _, _)| fixed_slots.contains(slot.as_str()));
    let mut occupied = BTreeSet::new();
    let mut rooms = BTreeSet::new();
    let mut dorm = DormRoom {
        level: 0,
        occupants: 0,
    };
    let mut dorm_seats = 0_i64;
    let mut room_seats = BTreeMap::<&str, Option<usize>>::new();
    let can_change = |room: &str| matches!(room, "MANUFACTURE" | "TRADING" | "CONTROL" | "DORMITORY");
    let mut fixed = BTreeMap::<i64, &str>::new();
    for (_, room, level, members) in &slots {
        if *level < 0 || members.iter().any(|inst| !occupied.insert(*inst)) {
            return None;
        }
        for &id in members { original_home.insert(id, room.as_str()); }
        rooms.insert(room.as_str());
        if !can_change(room) {
            fixed.extend(members.iter().map(|&id| (id, room.as_str())));
        }
        // An unrecognized capacity stays unbounded. A populated over-capacity
        // room is never treated as having fewer seats than it started with.
        let capacity = crate::room::room_capacity(package, room, *level)
            .and_then(|n| usize::try_from(n).ok())
            .map(|n| n.max(members.len()));
        let total = room_seats.entry(room.as_str()).or_insert(Some(0));
        *total = total.zip(capacity).and_then(|(a, b)| a.checked_add(b));
        if room == "DORMITORY" {
            let capacity = if *level > 0 {
                crate::room::room_capacity(package, room, *level)?
            } else {
                0
            };
            let seats = capacity.max(i64::try_from(members.len()).ok()?);
            dorm_seats = dorm_seats.checked_add(seats)?;
            dorm.level = dorm.level.max(*level);
            dorm.occupants = dorm.occupants.max(seats);
        }
    }
    let mut ctx = ctx_from_slots(&slots, true);
    ctx.dorm_occupants = dorm_seats;

    let mut roster = Vec::new();
    let mut sources = Vec::new();
    for key in state.object_keys(&["troop", "chars"])? {
        let id = state.get_str(&["troop", "chars", &key, "charId"])?;
        let level = state
            .get_i64(&["troop", "chars", &key, "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", &key, "evolvePhase"])
            .unwrap_or(0);
        let inst = key.parse::<i64>().ok()?;
        roster.push(inst);
        for &room in &rooms {
            // The finite planning model cannot move occupants in or out of
            // power, reception, office, training and the other fixed rooms.
            if match fixed.get(&inst) {
                Some(&home) => home != room,
                None => !can_change(room),
            } {
                continue;
            }
            let buffs =
                active_buffs_with_slot_selection(package, &id, level, phase, room, false, true);
            if !buffs.is_empty() {
                let old = original_home.get(&inst).copied();
                let final_home = assigned_home.get(&inst).copied();
                let can_supply = frozen.is_empty() || !can_change(room) || old == Some(room)
                    || final_home == Some(room) || (final_home.is_none() && !room_fully_fixed(room));
                sources.push((inst, room, buffs, can_supply));
            }
        }
    }
    let mut counts = |term: fn(&str) -> Option<String>| {
        let terms = sources
            .iter()
            .flat_map(|(_, _, buffs, _)| buffs)
            .filter_map(|buff| term(&buff.description));
        term_counts(state, package, &roster, terms)
    };
    ctx.control_factions = counts(control_faction_term);
    // These terms are counted only among occupants of the control center.
    if let Some(Some(seats)) = room_seats.get("CONTROL") {
        let seats = i64::try_from(*seats).ok()?;
        for count in ctx.control_factions.values_mut() {
            *count = (*count).min(seats);
        }
    }
    ctx.external_factions = counts(external_faction_term);
    ctx.work_tag_counts = counts(work_facility_term);

    let mut pool = HashMap::new();
    let mut rules = Vec::new();
    let mut suppliers = BTreeMap::new();
    let mut by_room = BTreeMap::<(String, &str), Vec<i64>>::new();
    for (inst, room, buffs, can_supply) in sources {
        rules.extend(transformation_rules(&buffs));
        if !can_supply { continue; }
        let local = (room == "DORMITORY").then_some(dorm);
        let mut best = HashMap::new();
        for ap in [0.0, MAX_AP as f64] {
            for (tag, points) in produce_for_room(&buffs, &ctx, Some(ap), local) {
                let value = best.entry(tag).or_insert(0_i64);
                *value = (*value).max(points);
            }
        }
        for (tag, points) in best {
            if room == "CONTROL" && tag == "bd_mujica" && points > 0 {
                suppliers.insert(inst, points);
            }
            by_room.entry((tag, room)).or_default().push(points);
        }

    }
    for ((tag, room), mut points) in by_room {
        // Still relax different resources independently and allow the same
        // worker to supply different room types. Within one resource and room
        // type, however, each source needs a distinct seat. The control-room
        // Passion bound already uses named suppliers and charges the seats
        // itself, so preserve all its candidates for that second relaxation.
        if !(room == "CONTROL" && tag == "bd_mujica") {
            if let Some(Some(seats)) = room_seats.get(room) {
                points.sort_unstable_by(|a, b| b.cmp(a));
                points.truncate(*seats);
            }
        }
        let sum = pool.entry(tag).or_insert(0_i64);
        *sum = points.into_iter().try_fold(*sum, i64::checked_add)?;
    }
    apply_rules(&mut pool, &rules).ok()?;
    pool.retain(|_, value| *value > 0);
    Some((pool, suppliers))
}

/// 解析出的富文本数值：值与是否带 `%`。
#[derive(Debug, Clone, Copy)]
struct TagNumber {
    value: f64,
    has_percent: bool,
    /// 数值结束位置（闭合标签 `<` 之前）。
    end: usize,
}

/// 从 `<@cc.vup>` / `<@cc.vdown>` 标签处解析数值。
fn parse_tag_number_at(text: &str, tag_start: usize) -> Option<TagNumber> {
    let rest = &text[tag_start..];
    let close = rest.find(">")?;
    let inner = &rest[close + 1..];
    let end = inner.find("<")?;
    let raw = inner[..end].trim();
    let has_percent = raw.ends_with("%");
    let value = raw.trim_end_matches("%").parse::<f64>().ok()?;
    Some(TagNumber {
        value,
        has_percent,
        end: tag_start + close + 1 + end,
    })
}

/// `from` 之后第一个富文本数值标签的位置（vup/vdown 取靠前者）。
fn next_number_tag(text: &str, from: usize) -> Option<usize> {
    let mut best: Option<usize> = None;
    for tag in ["<@cc.vup>", "<@cc.vdown>"] {
        if let Some(pos) = text[from..].find(tag) {
            let at = from + pos;
            best = Some(best.map_or(at, |cur| cur.min(at)));
        }
    }
    best
}

/// `from` 之后第一个富文本数值。
fn first_number_after(text: &str, from: usize) -> Option<TagNumber> {
    let at = next_number_tag(text, from)?;
    parse_tag_number_at(text, at)
}

/// `from` 之后第一个可解析的富文本数值（任意 `<@cc.*>` 标签：官方用 kw 承载阈值/步长）。
fn first_number_after_any(text: &str, from: usize) -> Option<TagNumber> {
    let mut cursor = from;
    while let Some(pos) = text[cursor..].find("<@cc.") {
        let at = cursor + pos;
        if let Some(parsed) = parse_tag_number_at(text, at) {
            return Some(parsed);
        }
        cursor = at + 4;
    }
    None
}

/// `at` 之前紧邻的富文本数值（标签与 `at` 之间只允许 `</>`/点/层/个/空白）。
fn number_before(text: &str, at: usize) -> Option<TagNumber> {
    let head = &text[..at];
    let mut cursor = 0;
    let mut found: Option<usize> = None;
    while let Some(pos) = head[cursor..].find("<@cc.") {
        let tag_at = cursor + pos;
        if let Some(parsed) = parse_tag_number_at(head, tag_at) {
            let gap = head[parsed.end..]
                .trim_start_matches(|c: char| c == '<' || c == '/' || c == '>' || c == ' ')
                .trim_end_matches('<');
            if gap.is_empty() || gap == "点" || gap == "层" || gap == "个" || gap == "处" {
                found = Some(tag_at);
            }
        }
        cursor = tag_at + 4;
        if cursor >= head.len() {
            break;
        }
    }
    let tag_at = found?;
    parse_tag_number_at(head, tag_at)
}

/// 文本里所有资源点标记（`<$cc.bd_x>` → `bd_x`），按出现顺序。
fn resource_tags(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut cursor = 0;
    while let Some(pos) = text[cursor..].find("<$cc.") {
        let start = cursor + pos + 5;
        let Some(end) = text[start..].find(">") else {
            break;
        };
        let tag = &text[start..start + end];
        if tag.starts_with("bd_") {
            out.push(tag);
        }
        cursor = start + end;
    }
    out
}

/// 某个资源点标记在文本里的首次位置（`<$cc.bd_x>` 的起始偏移）。
fn resource_tag_position(text: &str, tag: &str) -> Option<usize> {
    text.find(&format!("<$cc.{tag}>"))
}

/// 取某个资源点标记的数值：优先标签之后的 `+N`，否则取标签紧前方的数值。
fn value_for_tag(text: &str, tag: &str) -> Option<f64> {
    let pos = resource_tag_position(text, tag)?;
    if let Some(after) = first_number_after(text, pos) {
        return Some(after.value);
    }
    number_before(text, pos).map(|before| before.value)
}

/// 通用「每 N 点/个/瓶/层 <资源> … +M%」消费倍率（返回百分点；5.0 表示 +5%）。
///
/// 与产出端共享同一套步长/单位识别，供加工站等消费方复用（frost 的
/// `每 1 点 bd_ash 额外提升 5%`）。识别不到消费句式时返回 `None`。
pub fn resource_point_scaled_percent(
    description: &str,
    pool: &HashMap<String, i64>,
) -> Option<f64> {
    let at = description.find('每')?;
    let mut rest = description[at + 3..].trim_start();
    if let Some(tail) = rest.strip_prefix("拥有") {
        rest = tail.trim_start();
    } else if let Some(tail) = rest.strip_prefix('有') {
        rest = tail.trim_start();
    }
    let (step, after_step) = if rest.starts_with("<@cc.") {
        let number = parse_tag_number_at(rest, 0)?;
        (number.value, &rest[number.end..])
    } else {
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        (rest[..digits].parse::<f64>().ok()?, &rest[digits..])
    };
    if step <= 0.0 {
        return None;
    }
    let after = after_step.trim_start();
    let after = after
        .strip_prefix("</>")
        .map(str::trim_start)
        .unwrap_or(after);
    let unit_len = match after.chars().next()? {
        '点' => '点'.len_utf8(),
        '瓶' => '瓶'.len_utf8(),
        '个' => '个'.len_utf8(),
        '层' => '层'.len_utf8(),
        _ => return None,
    };
    let mut tail = &after[unit_len..];
    while tail.starts_with("<@cc.") {
        let close = tail.find('>')?;
        tail = &tail[close + 1..];
    }
    let tag_start = tail.strip_prefix("<$cc.")?;
    let tag_end = tag_start.find('>')?;
    let tag = &tag_start[..tag_end];
    if !tag.starts_with("bd_") {
        return None;
    }
    // parse_percent_values 返回小数（0.05 = 5%），这里统一换算成百分点。
    let percent = crate::mood::parse_percent_values(&tag_start[tag_end..])
        .first()
        .copied()?;
    let points = pool.get(tag).copied().unwrap_or(0).max(0) as f64;
    Some((points / step).floor() * percent * 100.0)
}

/// 是否是「每（有/拥有）N 点/瓶/个/层 <资源> …」的**消费**子句（产出判断要跳过）。
///
/// 官方三种写法都要识别：富文本步长（`<@cc.vup>N</>`）、纯数字步长（`每有1个`）、
/// 「每拥有」前缀，以及步长与资源标签之间的富文本包裹（`个<@cc.kw><$cc.bd_malist>`）。
fn is_consumption_clause(text: &str) -> bool {
    let mut search = 0usize;
    while let Some(pos) = text[search..].find('每') {
        let at = search + pos;
        let mut rest = text[at + 3..].trim_start();
        if let Some(tail) = rest.strip_prefix("拥有") {
            rest = tail.trim_start();
        } else if let Some(tail) = rest.strip_prefix('有') {
            rest = tail.trim_start();
        }
        let after_step = if rest.starts_with("<@cc.") {
            parse_tag_number_at(rest, 0).map(|number| number.end)
        } else {
            let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits == 0 {
                search = at + 3;
                continue;
            }
            Some(digits)
        };
        let Some(end) = after_step else {
            search = at + 3;
            continue;
        };
        let after = rest[end..].trim_start();
        let after = after
            .strip_prefix("</>")
            .map(str::trim_start)
            .unwrap_or(after);
        let unit_tail = after
            .strip_prefix('点')
            .or_else(|| after.strip_prefix('瓶'))
            .or_else(|| after.strip_prefix('个'))
            .or_else(|| after.strip_prefix('层'));
        let Some(mut tail) = unit_tail else {
            search = at + 3;
            continue;
        };
        while tail.starts_with("<@cc.") {
            if let Some(close) = tail.find('>') {
                tail = &tail[close + 1..];
            } else {
                break;
            }
        }
        if tail.starts_with("<$cc.bd_") {
            return true;
        }
        search = at + 3;
        if search >= text.len() {
            break;
        }
    }
    false
}

/// 「最多 N 名」里的纯数字上限（与富文本数值不同，官方这里用普通文本）。
fn plain_number_after(text: &str, phrase: &str) -> Option<i64> {
    let pos = text.find(phrase)? + phrase.len();
    let rest = text[pos..].trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<i64>().ok()
}

/// 去掉子句里的「…转化为…」尾巴（转化部分由池处理，子句前半段仍是产出）。
fn strip_transformation(clause: &str) -> &str {
    let Some(convert) = clause.find("转化为") else {
        return clause;
    };
    match clause[..convert].rfind("每") {
        Some(cut) => &clause[..cut],
        None => clause,
    }
}

/// 单名干员的资源点产出（不含转化）。
pub fn resource_point_produce(
    buffs: &[ActiveBuff],
    ctx: &ResourcePointCtx,
    self_ap: Option<i64>,
) -> HashMap<String, i64> {
    produce_for_room(buffs, ctx, self_ap.map(|ap| ap as f64), None)
}

fn produce_for_room(
    buffs: &[ActiveBuff],
    ctx: &ResourcePointCtx,
    self_ap: Option<f64>,
    dorm: Option<DormRoom>,
) -> HashMap<String, i64> {
    let mut out: HashMap<String, i64> = HashMap::new();
    for buff in buffs {
        let desc = buff.description.as_str();
        if !desc.contains("<$cc.") && !desc.contains("工程机器人") {
            continue;
        }
        for clause in desc
            .split("；")
            .flat_map(|part| part.split(";"))
            .flat_map(|part| part.split("，同时"))
        {
            if !clause.contains("<$cc.")
                && !(clause.contains("工程机器人") && clause.contains("每级"))
            {
                continue;
            }
            let cleaned = strip_transformation(clause);
            let is_robot = cleaned.contains("工程机器人") && cleaned.contains("每级");
            if !cleaned.contains("<$cc.") && !is_robot {
                continue;
            }
            if is_consumption_clause(cleaned) {
                continue;
            }
            // 阈值子句（`如果…达到 N 瓶，则额外提升 X%`）只描述加成门槛，不产出资源点。
            if cleaned.contains("达到") {
                continue;
            }
            // 0) 中枢派系计数：`控制中枢内每有 N 名<派系>干员 → +M`（须排在「名<$cc.」守卫之前）。
            if cleaned.contains("中枢内每有") {
                let Some(term) = control_faction_term(cleaned) else {
                    continue;
                };
                let count = ctx.control_factions.get(&term).copied().unwrap_or(0);
                let Some(step) = step_after_phrase(cleaned, "中枢内每有") else {
                    continue;
                };
                if step <= 0 || count <= 0 {
                    continue;
                }
                for tag in resource_tags(cleaned) {
                    if let Some(value) = value_for_tag(cleaned, tag) {
                        let gain = (value as i64) * (count / step);
                        if gain != 0 {
                            *out.entry(tag.to_string()).or_insert(0) += gain;
                        }
                    }
                }
                continue;
            }
            // 0.5) 工作设施术语计数：`每个<$cc.g.X>…干员进驻在宿舍和活动室以外的设施 → +M`。
            if cleaned.contains("宿舍和活动室以外") {
                let Some(term) = work_facility_term(cleaned) else {
                    continue;
                };
                let cap = plain_number_after(cleaned, "最多")
                    .unwrap_or(i64::MAX)
                    .max(0);
                let count = ctx
                    .work_tag_counts
                    .get(&term)
                    .copied()
                    .unwrap_or(0)
                    .min(cap);
                if count <= 0 {
                    continue;
                }
                let step = if cleaned.contains("每个") {
                    1
                } else {
                    let from = cleaned.find("每有").unwrap_or(0);
                    match first_number_after(cleaned, from) {
                        Some(number) if number.value as i64 > 0 => number.value as i64,
                        _ => continue,
                    }
                };
                for tag in resource_tags(cleaned) {
                    if let Some(value) = value_for_tag(cleaned, tag) {
                        let gain = (value as i64) * count / step;
                        if gain != 0 {
                            *out.entry(tag.to_string()).or_insert(0) += gain;
                        }
                    }
                }
                continue;
            }
            // 0.6) 招募位产出：`每个招募位（不包含初始招募位）… +M`（招募位数 = 办公室等级）。
            if cleaned.contains("每个招募位") {
                let slots = ctx.extra_recruit_slots.max(0);
                if slots <= 0 {
                    continue;
                }
                for tag in resource_tags(cleaned) {
                    if let Some(value) = value_for_tag(cleaned, tag) {
                        let gain = (value as i64) * slots;
                        if gain != 0 {
                            *out.entry(tag.to_string()).or_insert(0) += gain;
                        }
                    }
                }
                continue;
            }
            // 0.7) 中枢外派系计数：`每有 N 名<$cc.g.X>干员 → +M`。
            if cleaned.contains("每有") && cleaned.contains("名<$cc.") {
                let Some(term) = external_faction_term(cleaned) else {
                    continue;
                };
                let count = ctx.external_factions.get(&term).copied().unwrap_or(0);
                let Some(step) = step_after_phrase(cleaned, "每有").filter(|step| *step > 0)
                else {
                    continue;
                };
                let cap = plain_number_after(cleaned, "最多")
                    .unwrap_or(i64::MAX)
                    .max(0);
                let count = count.min(cap);
                if count <= 0 {
                    continue;
                }
                for tag in resource_tags(cleaned) {
                    if let Some(value) = value_for_tag(cleaned, tag) {
                        let gain = (value as i64) * (count / step);
                        if gain != 0 {
                            *out.entry(tag.to_string()).or_insert(0) += gain;
                        }
                    }
                }
                continue;
            }
            if cleaned.contains("名<$cc.") {
                continue;
            }
            // 1) 工程机器人：基建内除通道/电梯外每间设施每级 +1，受「上限 N 个」限制。
            if is_robot {
                let cap = cleaned
                    .find("上限")
                    .and_then(|pos| first_number_after(cleaned, pos))
                    .map(|number| number.value as i64)
                    .unwrap_or(i64::MAX);
                let robots = ctx.facility_level_sum.min(cap.max(0));
                if robots > 0 {
                    *out.entry("bd_malist".to_string()).or_insert(0) += robots;
                }
                continue;
            }
            // 2) 宿舍人数乘算：`(该)宿舍内每有 N 名干员 → +M`。
            if let Some(pos) = cleaned.find("宿舍内每有") {
                if !cleaned.contains("名干员") {
                    continue;
                }
                let Some(step) = first_number_after_any(cleaned, pos) else {
                    continue;
                };
                let step = step.value as i64;
                let occupants = dorm
                    .filter(|_| cleaned.contains("该宿舍内每有"))
                    .map_or(ctx.dorm_occupants, |dorm| dorm.occupants);
                if step <= 0 || occupants <= 0 {
                    continue;
                }
                for tag in resource_tags(cleaned) {
                    if let Some(value) = value_for_tag(cleaned, tag) {
                        let gain = (value as i64) * occupants / step;
                        if gain != 0 {
                            *out.entry(tag.to_string()).or_insert(0) += gain;
                        }
                    }
                }
                continue;
            }
            // 3) 宿舍等级：`当前宿舍每级提供 N 层/个 <资源>`。
            if let Some(pos) = cleaned.find("当前宿舍每级提供") {
                let Some(step) = first_number_after(cleaned, pos) else {
                    continue;
                };
                let level = dorm.map_or(ctx.dorm_level_sum, |dorm| dorm.level);
                for tag in resource_tags(cleaned) {
                    let gain = (step.value as i64) * level;
                    if gain != 0 {
                        *out.entry(tag.to_string()).or_insert(0) += gain;
                    }
                }
                continue;
            }
            // 4) 自身心情档位：`当自身心情大于 N 时` / `当自身心情处于 N 以下时`。
            let mood = if let Some(pos) = cleaned.find("当自身心情大于") {
                Some((pos, true))
            } else {
                cleaned.find("当自身心情处于").map(|pos| (pos, false))
            };
            if let Some((pos, greater)) = mood {
                let Some(threshold) = first_number_after_any(cleaned, pos) else {
                    continue;
                };
                let Some(ap) = self_ap else {
                    continue;
                };
                let need = ((threshold.value as i64) * MOOD_AP_PER_POINT) as f64;
                let ok = if greater { ap > need } else { ap <= need };
                if !ok {
                    continue;
                }
                for tag in resource_tags(cleaned) {
                    if let Some(value) = value_for_tag(cleaned, tag) {
                        *out.entry(tag.to_string()).or_insert(0) += value as i64;
                    }
                }
                continue;
            }
            // 5) 无条件产出：标签后的数值优先，否则标签前的数值；带 % 的是加成，不是资源点。
            for tag in resource_tags(cleaned) {
                let pos = resource_tag_position(cleaned, tag);
                let value = pos
                    .and_then(|pos| first_number_after(cleaned, pos))
                    .filter(|number| !number.has_percent)
                    .or_else(|| pos.and_then(|pos| number_before(cleaned, pos)))
                    .filter(|number| !number.has_percent);
                if let Some(number) = value {
                    *out.entry(tag.to_string()).or_insert(0) += number.value as i64;
                }
            }
        }
    }
    out
}
/// `from` 之后第一个资源点标记。
fn resource_tag_after(text: &str, from: usize) -> Option<&str> {
    let pos = text[from..].find("<$cc.")? + from + 5;
    let end = text[pos..].find(">")?;
    let tag = &text[pos..pos + end];
    if tag.starts_with("bd_") {
        Some(tag)
    } else {
        None
    }
}

/// 从全部描述里提取「每 N 点/层/个 X 转化为 M 点 Y」规则。
fn transformation_rules(buffs: &[ActiveBuff]) -> Vec<ResourceConversion> {
    let mut rules = Vec::new();
    for buff in buffs {
        let desc = buff.description.as_str();
        if !desc.contains("转化为") {
            continue;
        }
        for clause in desc.split("；").flat_map(|part| part.split(";")) {
            let Some(convert) = clause.find("转化为") else {
                continue;
            };
            let head = &clause[..convert];
            let Some(per_pos) = head.rfind("每") else {
                continue;
            };
            let Some(per) = first_number_after(head, per_pos) else {
                continue;
            };
            let input_points = per.value as i64;
            if input_points <= 0 {
                continue;
            }
            let Some(from_tag) = resource_tag_after(head, per_pos) else {
                continue;
            };
            let tail = &clause[convert + "转化为".len()..];
            let Some(multiplier) = first_number_after(tail, 0) else {
                continue;
            };
            let Some(to_tag) = resource_tag_after(tail, 0) else {
                continue;
            };
            let output_points = multiplier.value as i64;
            if output_points <= 0 || from_tag == to_tag {
                continue;
            }
            rules.push(ResourceConversion {
                input_points,
                source: from_tag.to_string(),
                output_points,
                target: to_tag.to_string(),
            });
        }
    }
    rules
}

#[derive(Debug, Clone)]
struct ResourceConversion {
    input_points: i64,
    source: String,
    output_points: i64,
    target: String,
}

/// Convert intermediate products as derived values; source points remain available to other skills.
fn apply_rules(pool: &mut HashMap<String, i64>, rules: &[ResourceConversion]) -> Result<(), RuleError> {
    let mut outgoing = BTreeMap::<String, Vec<&ResourceConversion>>::new();
    let mut edges = BTreeMap::<String, BTreeSet<String>>::new();
    let mut indegree = BTreeMap::<String, usize>::new();
    for rule in rules {
        outgoing.entry(rule.source.clone()).or_default().push(rule);
        indegree.entry(rule.source.clone()).or_default();
        indegree.entry(rule.target.clone()).or_default();
        if edges
            .entry(rule.source.clone())
            .or_default()
            .insert(rule.target.clone())
        {
            *indegree.entry(rule.target.clone()).or_default() += 1;
        }
    }
    for conversions in outgoing.values_mut() {
        conversions.sort_by(|left, right| {
            (&left.target, left.input_points, left.output_points).cmp(&(
                &right.target,
                right.input_points,
                right.output_points,
            ))
        });
    }

    let mut ready: BTreeSet<String> = indegree
        .iter()
        .filter_map(|(tag, degree)| (*degree == 0).then_some(tag.clone()))
        .collect();
    let mut converted = pool.clone();
    let mut visited = 0;
    while let Some(source) = ready.iter().next().cloned() {
        ready.remove(&source);
        visited += 1;
        let available = converted.get(&source).copied().unwrap_or(0).max(0);
        if let Some(conversions) = outgoing.get(&source) {
            for rule in conversions {
                let gained = (available / rule.input_points).saturating_mul(rule.output_points);
                if gained > 0 {
                    let target = converted.entry(rule.target.clone()).or_default();
                    *target = target.saturating_add(gained);
                }
            }
        }
        if let Some(targets) = edges.get(&source) {
            for target in targets {
                let degree = indegree
                    .get_mut(target)
                    .ok_or_else(|| RuleError::internal("基建资源转化图索引不完整"))?;
                *degree -= 1;
                if *degree == 0 {
                    ready.insert(target.clone());
                }
            }
        }
    }

    if visited != indegree.len() {
        return Err(RuleError::internal("基建资源点转化关系存在循环"));
    }
    *pool = converted;
    Ok(())
}

fn active_from_state(
    state: &mut PlayerState,
    package: &Package,
    slots: &[(String, String, i64, Vec<i64>)],
) -> HashMap<i64, Vec<ActiveBuff>> {
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    let mut active = HashMap::new();
    for (_, room, _, members) in slots {
        for inst in members {
            let key = inst.to_string();
            let Some(id) = state.get_str(&["troop", "chars", &key, "charId"]) else {
                continue;
            };
            let level = state.get_i64(&["troop", "chars", &key, "level"]).unwrap_or(1);
            let phase = state.get_i64(&["troop", "chars", &key, "evolvePhase"]).unwrap_or(0);
            let dispersed = highest_per_slot
                && room != "DORMITORY"
                && read_building_ap(state, &key).unwrap_or(MAX_AP as f64) <= 0.0;
            let buffs = active_buffs_with_slot_selection(
                package, &id, level, phase, room, dispersed, highest_per_slot,
            );
            active.insert(*inst, buffs);
        }
    }
    active
}

/// 从玩家状态读取槽位与激活技能后，沿用在岗快照的全局池计算。
pub fn resource_pool_from_state(
    state: &mut PlayerState,
    package: &Package,
) -> Result<HashMap<String, i64>, RuleError> {
    let slots = room_slots_of(state);
    let active = active_from_state(state, package, &slots);
    resource_pool_from_active(state, &slots, &active, Some(package))
}

/// 将技能中的转化关系应用到给定资源池。
pub fn apply_transformations(
    pool: &mut HashMap<String, i64>,
    buffs: &[ActiveBuff],
) -> Result<(), RuleError> {
    let rules = transformation_rules(buffs);
    apply_rules(pool, &rules)
}

/// 房间投影：把每名在岗干员的产出写回其所在房间的 `buff.point`（官方线格式口径）。
///
/// `slots` 是 (槽位, 房间类型, 等级, 在岗实例) 列表，与 `mood::recompute_char_scales` 共用一次扫描；
/// `active` 是每个在岗实例已解析的激活技能。写盘口径：
/// - 只处理**已有 `buff` 对象**的房间（不凭空创建房间 buff）；
/// - 产出里 ≤0 的标签不创建，官方 `point: {}` 保持空对象；
/// - 不再产出的旧标签归零（状态层没有键删除，沿用 apCost 投影的「写 0 等价于缺失」约定）。
pub fn write_from_active(
    state: &mut PlayerState,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
) -> Result<usize, RuleError> {
    let mut produced: HashMap<(String, String), HashMap<String, i64>> = HashMap::new();
    for_each_producer(state, slots, active, package, |slot, room, _, points| {
        if !points.is_empty() {
            let totals = produced.entry((room.to_owned(), slot.to_owned())).or_default();
            for (tag, value) in points {
                *totals.entry(tag).or_insert(0) += value;
            }
        }
    });
    let mut changed = 0usize;
    for (slot_id, room_type, _, _) in slots {
        let base = |state: &mut PlayerState| -> bool {
            state
                .get(&[
                    "building",
                    "rooms",
                    room_type.as_str(),
                    slot_id.as_str(),
                    "buff",
                ])
                .is_some()
        };
        if !base(state) {
            continue;
        }
        let path_point = [
            "building",
            "rooms",
            room_type.as_str(),
            slot_id.as_str(),
            "buff",
            "point",
        ];
        let current = state.object_keys(&path_point).unwrap_or_default();
        let desired = produced
            .get(&(room_type.clone(), slot_id.clone()))
            .cloned()
            .unwrap_or_default();
        for tag in &current {
            let have = state
                .get_i64(&[
                    "building",
                    "rooms",
                    room_type.as_str(),
                    slot_id.as_str(),
                    "buff",
                    "point",
                    tag.as_str(),
                ])
                .unwrap_or(0);
            let want = desired.get(tag).copied().unwrap_or(0);
            if have != want {
                state.set_i64(
                    &[
                        "building",
                        "rooms",
                        room_type.as_str(),
                        slot_id.as_str(),
                        "buff",
                        "point",
                        tag.as_str(),
                    ],
                    want,
                )?;
                changed += 1;
            }
        }
        for (tag, want) in &desired {
            if *want <= 0 || current.iter().any(|existing| existing == tag) {
                continue;
            }
            state.set_i64(
                &[
                    "building",
                    "rooms",
                    room_type.as_str(),
                    slot_id.as_str(),
                    "buff",
                    "point",
                    tag.as_str(),
                ],
                *want,
            )?;
            changed += 1;
        }
    }
    Ok(changed)
}

/// 独立入口：从当前状态与内容包重算房间资源点投影（测试/工具用）。
pub fn apply_resource_point_projection(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<usize, RuleError> {
    let Some(package) = package else {
        return Ok(0);
    };
    let slots = room_slots_of(state);
    let active = active_from_state(state, package, &slots);
    write_from_active(state, &slots, &active, Some(package))
}
