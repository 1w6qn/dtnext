mod bonuses;

pub(super) use bonuses::dorm_bonuses;

use dtnext_rules_core::some_or;
use crate::building_timeline::ActivationFlag;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use super::*;

pub const DORM_SCOPE_FIX: ActivationFlag = ActivationFlag(&["building", "dormSkillScopeFixAt"]);
pub const DORM_MEASURE_SCOPE: ActivationFlag = ActivationFlag(&["building", "dormMeasureScopeAt"]);
pub const DORM_SELF_COUNT_FIX: ActivationFlag = ActivationFlag(&["building", "dormSelfCountFixAt"]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DormScope {
    All,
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DormBuffSplit {
    pub all: Vec<DormBuffEntry>,
    pub self_only: Vec<DormBuffEntry>,
    pub single: Vec<DormBuffEntry>,
    pub shared: Vec<DormBuffEntry>,
    /// `dorm_recExcludeOther`：只给自己恢复、且不叠加其他来源（独占口径）。
    pub exclude_self: Vec<DormBuffEntry>,
    pub conditionals: Vec<DormConditional>,
    /// `dorm_rec_oneself2` 的第二段：按同宿舍其他干员数量追加给持有者自身。
    self_per_other: Vec<DormBuffEntry>,
    individuals: Vec<DormIndividualEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DormConditionKind {
    EntityCount {
        keyword: String,
        per: f64,
        cap: Option<i64>,
    },
    RoomCount { room: &'static str, per: f64 },
    /// 每个额外招募位提供 `per` 点/时（不含初始位，数量 = 办公室等级）。
    RecruitSlots { per: f64 },
    PerLevel { per: f64 },
    PerUnfull { per: f64 },
    /// 心情不高于 `threshold_points` 点的成员额外 `extra` 点/时（1 点 = 360000 AP）。
    MoodAtMost { threshold_points: i64, extra: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DormConditional {
    pub group: String,
    pub base: f64,
    pub kind: DormConditionKind,
}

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

pub(super) fn keyword_text(description: &str) -> Option<&str> {
    let start = description.find("<@cc.kw>")? + "<@cc.kw>".len();
    let rest = &description[start..];
    let end = rest.find("</>")?;
    Some(&rest[..end])
}

fn group_term_id(description: &str) -> Option<String> {
    let start = description.find("<$cc.g.")? + "<$cc.g.".len();
    let rest = &description[start..];
    let end = rest.find('>')?;
    Some(format!("cc.g.{}", &rest[..end]))
}

fn entity_cap(description: &str) -> Option<i64> {
    let start = description.find("最多")?;
    let rest = &description[start..];
    let digits = rest.find("<@cc.kw>")? + "<@cc.kw>".len();
    let tail = &rest[digits..];
    let end = tail.find('<').unwrap_or(tail.len());
    tail[..end].trim().parse::<i64>().ok()
}

/// 宿舍恢复按 floor(全基建资源池 / 步长) × 每步恢复量计算，产出者可在其他房间。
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
pub fn sub_profession_keyword(keyword: &str) -> Option<&'static str> {
    match keyword {
        "行医" => Some("wandermedic"),
        _ => None,
    }
}

fn count_entities(
    stationed: &[(i64, String)],
    keyword: &str,
    package: &Package,
    meta_cache: &mut std::collections::HashMap<String, (Option<String>, Option<String>)>,
) -> i64 {
    let mut count = 0;
    for (_, char_id) in stationed {
        let meta = meta_cache.entry(char_id.clone()).or_insert_with(|| {
            match package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) {
                Some(rec) => (
                    rec.str("SubProfessionId").map(str::to_owned),
                    rec.str("GroupId").map(|group| group.to_ascii_lowercase()),
                ),
                None => (None, None),
            }
        });
        let matched = if let Some(term) = keyword.strip_prefix("cc.g.") {
            meta.1.as_deref() == Some(term.to_ascii_lowercase().as_str())
        } else {
            sub_profession_keyword(keyword).is_some_and(|sub| Some(sub) == meta.0.as_deref())
        };
        if matched {
            count += 1;
        }
    }
    count
}

impl DormBuffSplit {
    fn split_owner_effect(&mut self, group: &str, description: &str) {
        for clause in description.split(['，', '；', '。']) {
            let personal = clause.contains("自身心情每小时恢复");
            let value = parse_vup_values(clause).first().copied().or_else(|| {
                if personal { parse_vdown_values(clause).first().copied() } else { None }
            });
            let Some(value) = value else { continue };
            let group = group.to_owned();
            if personal {
                self.self_only.push(DormBuffEntry { group, value });
            } else if clause.contains("除自身以外所有干员") {
                self.individuals.push(DormIndividualEntry {
                    group,
                    value,
                    target: DormIndividualTarget::EveryoneExceptOwner,
                });
            } else if clause.contains("所有干员") {
                self.all.push(DormBuffEntry { group, value });
            }
        }
    }
}

fn recovery_condition(id: &str, desc: &str, values: &[f64]) -> Option<(f64, DormConditionKind)> {
    let base = values.first().copied().unwrap_or_default();
    let per = values.get(1).copied().unwrap_or_default();
    let kind = if id.starts_with("dorm_rec_all&tired") && desc.contains("以下") {
        let (base, threshold, extra) = if desc.contains("所有干员") {
            (base, per, values.get(2).copied().unwrap_or_default())
        } else {
            (0.0, base, per)
        };
        let threshold_points = threshold.round() as i64;
        return Some((base, DormConditionKind::MoodAtMost { threshold_points, extra }));
    } else if id.starts_with("dorm_rec_all&unfull") && desc.contains("名心情未满的干员") && desc.contains("每有") {
        DormConditionKind::PerUnfull { per }
    } else if id.starts_with("dorm_rec_all&lv") && desc.contains("每级") {
        DormConditionKind::PerLevel { per }
    } else if id.starts_with("dorm_powToRecAll") && desc.contains("发电站") {
        DormConditionKind::RoomCount { room: "POWER", per }
    } else if id.starts_with("dorm_hireToRecAll") && desc.contains("每个招募位") {
        DormConditionKind::RecruitSlots { per }
    } else if desc.contains("每名") {
        let keyword = if id.starts_with("dorm_rec_all&profession") {
            keyword_text(desc).unwrap_or_default().to_string()
        } else if id.starts_with("dorm_rec_all&group") {
            group_term_id(desc)?
        } else {
            return None;
        };
        return Some((0.0, DormConditionKind::EntityCount {
            keyword,
            per: base,
            cap: entity_cap(desc),
        }));
    } else {
        return None;
    };
    Some((base, kind))
}

/// 资源点产出不计恢复。单体兼自身的两个值依次用于目标和自身。
fn split_dorm_buffs(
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
            out.split_owner_effect(&group, desc);
            continue;
        }
        let values = parse_vup_values(desc);
        let value = values.first().copied().unwrap_or_default();
        if let Some(package) = scope_package.filter(|_| group == "dorm_rec_toone") {
            if let Some((term, &value)) = group_term_id(desc).zip(values.first()) {
                let names = term_member_names(package, &term);
                if !names.is_empty() {
                    out.individuals.push(DormIndividualEntry {
                        group,
                        value,
                        target: DormIndividualTarget::Named(names),
                    });
                }
            }
        } else if id.starts_with("dorm_recExcludeOther") {
            out.exclude_self.push(DormBuffEntry { group, value });
        } else if id.starts_with("dorm_rec_single&oneself") {
            out.single.push(DormBuffEntry { group: group.clone(), value });
            out.self_only.push(DormBuffEntry {
                group,
                value: values.get(1).copied().unwrap_or_default(),
            });
        } else if dorm_self_count_fix && group == "dorm_rec_oneself2" && desc.contains("其他干员") {
            out.self_only.push(DormBuffEntry { group: group.clone(), value });
            if let Some(&value) = values.get(1) {
                out.self_per_other.push(DormBuffEntry { group, value });
            }
        } else if dorm_measure_scope && group == "dorm_rec_bd_n1_n3" {
            // 车尔尼的恢复使用普通单体目标锁，「小节」仍由资源点模块产出。
            if !values.is_empty() {
                out.single.push(DormBuffEntry { group, value });
            }
        } else if let Some((base, kind)) = recovery_condition(id, desc, &values) {
            out.conditionals.push(DormConditional { group, base, kind });
        } else {
            let target = match classify_dorm_scope(id) {
                DormScope::All => &mut out.all,
                DormScope::SelfOnly => &mut out.self_only,
                DormScope::Single => &mut out.single,
                DormScope::Shared => &mut out.shared,
            };
            target.push(DormBuffEntry { group, value });
        }
    }
    out
}

/// 同组取最高后求和（官方「同种效果取最高」；分组基线为该组首个值，保留负值语义）。
pub fn sum_by_group_max(entries: &[DormBuffEntry]) -> f64 {
    let mut best: BTreeMap<&str, f64> = BTreeMap::new();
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
                    named_members.extend(term_member_names(package, term));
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

activation_switch!(DORM_LOCK_ENABLED, dorm_lock_enabled, enable_dorm_lock);

fn lock_dorm_single_target(
    state: &mut PlayerState,
    slot: &str,
    owners: &[i64],
    eligible: impl Fn(i64) -> bool,
    fallback: Option<i64>,
) -> RuleResult<Option<i64>> {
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

#[derive(Debug, Clone, Default)]
pub(super) struct DormInfo {
    all_bonus: f64,
    team_bonus_of: HashMap<i64, f64>,
    individual_bonus_of: HashMap<i64, f64>,
    single_bonus: f64,
    single_target: Option<i64>,
    shared_per: f64,
    self_of: HashMap<i64, f64>,
    exclude_other: HashSet<i64>,
    conditionals: Vec<DormConditional>,
}

/// 官服宿舍 apCost.all 包含中枢加成，不含结构基础。无单体目标时 target 为 null。
/// 保留 point，不投影 self 和 exclude。
pub(super) fn write_dorm_projection(
    state: &mut PlayerState,
    slot_id: &str,
    dorm: &DormInfo,
    control_global: f64,
) -> RuleResult {
    let all = ["building", "rooms", "DORMITORY", slot_id, "buff", "apCost", "all"];
    write_i64_count(state, &all, points_to_scale(dorm.all_bonus + control_global))?;

    let single = |field| ["building", "rooms", "DORMITORY", slot_id, "buff", "apCost", "single", field];
    let target = dorm.single_target.map_or(Value::Null, |inst| Value::String(inst.to_string()));
    if state.get(&single("target")).as_ref() != Some(&target) {
        state.set_value(&single("target"), target)?;
    }
    write_i64_count(state, &single("value"), points_to_scale(dorm.single_bonus))?;
    Ok(())
}

/// 按座位顺序处理「患难之交」。满心情者与相邻前座互换，空位阻断交换，缺失 AP 视为满。
pub fn apply_dorm_mood_exchange(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
) -> RuleResult<usize> {
    let package = some_or!(package, return Ok(0));
    let ids = crate::room::current_assignment(state, room_slot_id);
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

pub fn exchange_dorm_pair(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
    prev: i64,
    highest_per_slot: bool,
) -> RuleResult<bool> {
    if inst <= 0 || prev <= 0 {
        return Ok(false);
    }
    let key = inst.to_string();
    let my_ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
    if my_ap < MAX_AP as f64 {
        return Ok(false);
    }
    let Some(operator) = Operator::read(state, &key) else { return Ok(false) };
    let active = operator.buffs(package, "DORMITORY", false, highest_per_slot);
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
    if BUILDING_AP_FIX.enabled(state) {
        state.set_f64(&ap_path, prev_ap)?;
        state.set_f64(&prev_path, my_ap)?;
    } else {
        state.set_i64(&ap_path, prev_ap as i64)?;
        state.set_i64(&prev_path, my_ap as i64)?;
    }
    Ok(true)
}

pub(super) struct DormControl {
    pub(super) global: f64,
    elite_names: Vec<String>,
    elite_recovery: f64,
}

pub(super) fn dorm_control(
    package: &Package,
    slots: &[RoomSlot],
    assigned: &HashMap<i64, usize>,
    active: &HashMap<i64, Vec<ActiveBuff>>,
    highest_per_slot: bool,
) -> DormControl {
    let mut control_best: HashMap<String, f64> = HashMap::new();
    let mut elite_dorm_recovery = 0.0_f64;
    for (inst, buffs) in active.iter() {
        if slots[assigned[inst]].room_type != "CONTROL" {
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
        term_member_names(package, "cc.g.elite")
    } else {
        Vec::new()
    };
    DormControl {
        global: dorm_global,
        elite_names: elite_dorm_names,
        elite_recovery: elite_dorm_recovery,
    }
}

pub(super) struct DormCensus<'a> {
    slots: &'a [RoomSlot],
    char_ids: &'a HashMap<i64, String>,
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    highest_per_slot: bool,
    stationed: Vec<(i64, String)>,
    room_counts: HashMap<&'static str, i64>,
    entity_counts: HashMap<String, i64>,
    meta_cache: HashMap<String, (Option<String>, Option<String>)>,
}

pub(super) fn dorm_census<'a>(
    activity_room_exclusion: bool,
    slots: &'a [RoomSlot],
    char_ids: &'a HashMap<i64, String>,
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    highest_per_slot: bool,
) -> DormCensus<'a> {
    let stationed: Vec<(i64, String)> = {
        let mut insts: Vec<i64> = if activity_room_exclusion {
            slots
                .iter()
                .filter(|info| info.room_type != "PRIVATE")
                .flat_map(|info| info.members.iter().copied())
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
    let mut room_counts: HashMap<&'static str, i64> =
        HashMap::new();
    for info in slots {
        if info.room_type == "POWER" {
            *room_counts.entry("POWER").or_insert(0) += 1;
        } else if info.room_type == "HIRE" {
            *room_counts.entry("HIRE").or_insert(0) += 1;
        }
    }
    DormCensus {
        slots,
        char_ids,
        active,
        highest_per_slot,
        stationed,
        room_counts,
        entity_counts: HashMap::new(),
        meta_cache: HashMap::new(),
    }
}

pub(super) fn dorm_scale(
    state: &mut PlayerState,
    package: &Package,
    info: &RoomSlot,
    inst: i64,
    char_ids: &HashMap<i64, String>,
    dorm: Option<&DormInfo>,
    control: &DormControl,
) -> RuleResult<i64> {
    let comfort = crate::diy::effective_dorm_comfort(state, Some(package), &info.slot_id)? as f64;
    if let Some(dorm) = dorm.filter(|dorm| dorm.exclude_other.contains(&inst)) {
        let self_points = dorm.self_of.get(&inst).copied().unwrap_or(0.0);
        Ok(points_to_scale(self_points))
    } else {
        let mut points = DORM_BASE_POINTS
            + DORM_PER_LEVEL_POINTS * info.level as f64
            + DORM_PER_COMFORT_POINTS * comfort
            + control.global;
        if char_ids
            .get(&inst)
            .and_then(|id| character_name(package, id))
            .is_some_and(|name| {
                control.elite_names.iter().any(|elite| elite == name)
            })
        {
            points += control.elite_recovery;
        }
        if let Some(dorm) = dorm {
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
        Ok(points_to_scale(points))
    }
}
