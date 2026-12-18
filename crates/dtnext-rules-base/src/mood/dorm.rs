//! 宿舍技能作用域、恢复目标、心情速率与宿舍投影。

use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use super::*;

const DORM_SCOPE_FIX: &[&str] = &["building", "dormSkillScopeFixAt"];
const DORM_MEASURE_SCOPE: &[&str] = &["building", "dormMeasureScopeAt"];
const DORM_SELF_COUNT_FIX: &[&str] = &["building", "dormSelfCountFixAt"];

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

/// 描述里关键词标签 `<@cc.kw>X</>` 的文本（如「行医」）。
pub(super) fn keyword_text(description: &str) -> Option<&str> {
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
/// 将技能描述中的中文职业名映射到子职业 ID。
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
            match package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) {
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

/// 资源点产出不计恢复。`dorm_rec_single&oneself` 的两个值依次用于目标和自身。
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
                let names = term_member_names(package, &term);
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

/// 单个宿舍槽位的技能修正（点/小时）。
#[derive(Debug, Clone, Default)]
pub(super) struct DormInfo {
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

/// 官服宿舍 apCost.all 包含中枢加成，不含结构基础。无单体目标时 target 为 null。
/// 保留 point，不投影 self 和 exclude。
pub(super) fn write_dorm_projection(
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

/// 按座位顺序处理「患难之交」。满心情者与相邻前座互换，空位阻断交换，缺失 AP 视为满。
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

pub fn exchange_dorm_pair(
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

pub(super) struct DormControl {
    pub(super) global: f64,
    elite_names: Vec<String>,
    elite_recovery: f64,
}

pub(super) fn dorm_control(
    package: &Package,
    slots: &[(String, SlotInfo)],
    assigned: &HashMap<i64, usize>,
    active: &HashMap<i64, Vec<ActiveBuff>>,
    highest_per_slot: bool,
) -> DormControl {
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
    slots: &'a [(String, SlotInfo)],
    char_ids: &'a HashMap<i64, String>,
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    highest_per_slot: bool,
    stationed: Vec<(i64, String)>,
    room_counts: HashMap<&'static str, i64>,
    entity_counts: HashMap<String, i64>,
    meta_cache: HashMap<String, (String, Option<String>)>,
}

pub(super) fn dorm_census<'a>(
    activity_room_exclusion: bool,
    slots: &'a [(String, SlotInfo)],
    char_ids: &'a HashMap<i64, String>,
    active: &'a HashMap<i64, Vec<ActiveBuff>>,
    highest_per_slot: bool,
) -> DormCensus<'a> {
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
    let mut room_counts: HashMap<&'static str, i64> =
        HashMap::new();
    for (_, info) in slots.iter() {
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

pub(super) fn dorm_bonuses(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    census: DormCensus<'_>,
    resource_pool: &HashMap<String, i64>,
    extra_recruit_slots: i64,
) -> Result<HashMap<String, DormInfo>, RuleError> {
    let DormCensus {
        slots, char_ids, active, highest_per_slot,
        stationed, room_counts, mut entity_counts, mut meta_cache,
    } = census;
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
                    .and_then(|id| package.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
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
                if let Some(rate) = dorm_resource_point_rate(&buff.description, resource_pool) {
                    point_extra = point_extra.max(rate);
                }
            }
        }
        let all_bonus = all_bonus + point_extra;
        let mut individual_bonus_of = HashMap::new();
        for target in info.members.iter().filter(|_| !individual_entries.is_empty()) {
            let target_name = char_ids
                .get(target)
                .and_then(|id| character_name(package, id));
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
            .and_then(|id| package.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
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
    Ok(dorm_info)
}

pub(super) fn dorm_scale(
    state: &mut PlayerState,
    package: &Package,
    (slot_id, info): &(String, SlotInfo),
    inst: i64,
    char_ids: &HashMap<i64, String>,
    dorm: Option<&DormInfo>,
    control: &DormControl,
) -> i64 {
    let comfort = crate::diy::effective_dorm_comfort(state, Some(package), slot_id) as f64;
    if let Some(dorm) = dorm.filter(|dorm| dorm.exclude_other.contains(&inst)) {
        // 「无法获得其他来源提供的心情恢复效果」：只有自身技能点数。
        let self_points = dorm.self_of.get(&inst).copied().unwrap_or(0.0);
        points_to_scale(self_points)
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
        points_to_scale(points)
    }
}
