mod slot_profiles;
use slot_profiles::{slot_rules, recruit_only};

// 招募开始时固定结果，结束后才公开 selectTags.pick。HIRE 撤员后仍可使用已积累的人脉。

use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTERS, GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::{GACHA_TABLE, GACHA_CLASS};
use dtnext_rules_core::item::Resource;
use serde::{Deserialize, Serialize};
use crate::char_grant::{grant_public_recruit, CharGetOutcome};

pub use recruit_only::{
    has_open_entry as recruit_only_entry_open, refresh as refresh_recruit_only,
};

const GACHA_TAGS: &str = "GachaTags";
const GACHA_RARITY_TABLE: &str = "RecruitRarityTable";
const GACHA_SPECIAL_TABLE: &str = "SpecialTagRarityTable";
const GACHA_DETAIL: &str = "RecruitDetail";
const RECRUIT_LICENSE_ID: &str = "7001";
const INSTANT_TICKET_ID: &str = "7002";
const TAG_COUNT: usize = 5;
const INITIAL_TAGS_PENDING: &[&str] = &["recruit", "initialTagsPending"];
/// 客户端 RecruitBuildConfigStateBean.MIN_BUILD_TIME / MAX_TAG_SELECT_NUM。
const MIN_RECRUIT_SECONDS: i64 = 3_600;
const MAX_SELECTED_TAGS: usize = 3;

struct RecruitChar {
    char_id: String,
    tags: Vec<i64>,
}

struct RecruitData {
    chars: Vec<RecruitChar>,
    by_rarity: Vec<Vec<usize>>,
    max_minutes: i64,
    rarity_table: BTreeMap<i64, (i64, i64)>,
    special_table: BTreeMap<i64, Vec<i64>>,
    candidate_tags: Vec<i64>,
}

fn strip_markup(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut depth = 0usize;
    for ch in line.chars() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn parse_recruitable(detail: &str) -> BTreeMap<String, i64> {
    // FBO 里段内换行是字面反斜杠 + n，先还原成真实换行。
    let normalized = detail.replace("\\n", "\n").replace('\r', "");
    let mut out = BTreeMap::new();
    let mut rarity: i64 = -1;
    for raw in normalized.split('\n') {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("----") {
            continue;
        }
        let stars = line.chars().take_while(|c| *c == '★').count();
        if stars > 0 && line.chars().all(|c| c == '★') {
            rarity = stars as i64 - 1;
            continue;
        }
        if rarity < 0 {
            continue;
        }
        for name in strip_markup(line).split('/') {
            let name = name.trim();
            if !name.is_empty() {
                out.insert(name.to_string(), rarity);
            }
        }
    }
    out
}

// 招募标签独立编号，旧内容包可以不带职业字典。
fn profession_tag(mask: i64) -> Option<i64> {
    Some(match dtnext_data::enums::profession_name(mask)? {
        "WARRIOR" => 1,
        "SNIPER" => 2,
        "TANK" => 3,
        "MEDIC" => 4,
        "SUPPORT" => 5,
        "CASTER" => 6,
        "SPECIAL" => 7,
        "PIONEER" => 8,
        _ => return None,
    })
}

fn load(package: &Package) -> RuleResult<RecruitData> {
    let mut tag_ids = BTreeSet::new();
    let mut name2tag: BTreeMap<String, i64> = BTreeMap::new();
    let mut rarity_table = BTreeMap::new();
    let mut special_table = BTreeMap::new();
    let root = package.root_record(GACHA_TABLE, GACHA_CLASS).or_bad_request("内容包缺少公开招募配置")?;
    let max_minutes = root.table("RecruitPool").and_then(|pool| pool.table("RecruitConstants"))
        .and_then(|constants| constants.i64("MaxRecruitTime")).filter(|n| *n > 0)
        .or_bad_request("内容包缺少公开招募最长时限")?;
    for tag in root.records(GACHA_TAGS) {
        let id = some_or!(tag.i64("TagId"), continue);
        // 男性和女性干员标签不参与公开招募。
        if !matches!(id, 1012 | 1013) {
            let name = some_or!(tag.str("TagName"), continue);
            tag_ids.insert(id);
            name2tag.insert(name.to_owned(), id);
        }
    }
    for entry in root.records(GACHA_RARITY_TABLE) {
        let minutes = some_or!(entry.i64("Key"), continue);
        let value = some_or!(entry.table("Value"), continue);
        rarity_table.insert(minutes, (value.i64_or_zero("RarityStart"), value.i64_or_zero("RarityEnd")));
    }
    for entry in root.records(GACHA_SPECIAL_TABLE) {
        let tag = entry.i64("Key").filter(|tag| tag_ids.contains(tag))
            .or_bad_request("公开招募特殊标签不在内容包标签表中")?;
        let list = entry.list("Value").or_bad_request("公开招募特殊标签缺少稀有度列表")?;
        let rarities: Vec<_> = (0..list.len()).map(|index| list.i64(index)
            .filter(|value| (0..=5).contains(value)).or_bad_request("公开招募特殊标签稀有度无效"))
            .collect::<RuleResult<_>>()?;
        RuleError::reject_if(rarities.is_empty() || special_table.insert(tag, rarities).is_some(),
            "公开招募特殊标签映射为空或重复")?;
    }
    let recruitable = root.str(GACHA_DETAIL).map(parse_recruitable).unwrap_or_default();
    let mut chars = Vec::new();
    let mut by_rarity: Vec<Vec<usize>> = vec![Vec::new(); 6];
    let mut keys = package
        .keys(CHARACTER_TABLE, CHARACTERS)
        .unwrap_or_default();
    keys.sort();
    for char_id in keys {
        // character_table 也收录同名陷阱；只接受可获得且与说明星级一致的干员。
        if !char_id.starts_with("char_") {
            continue;
        }
        let record = some_or!(package.record(CHARACTER_TABLE, CHARACTERS, &char_id), continue);
        // 招募说明文本用的是客户端本地化名（中文），机器人/联动干员则是英文名；
        // 因此同时接受 Name 与 Appellation 两种键。
        if record.bool("IsNotObtainable") == Some(true) {
            continue;
        }
        let rarity = record.i64_or_zero("Rarity");
        let name = record.str("Name");
        let appellation = record.str("Appellation");
        let matched = name
            .into_iter()
            .chain(appellation)
            .any(|candidate| recruitable.get(candidate) == Some(&rarity));
        if !matched || !(0..=5).contains(&rarity) {
            continue;
        }
        let mut tags = Vec::new();
        let mut add_tag = |tag| {
            if !tags.contains(&tag) { tags.push(tag); }
        };
        if let Some(list) = record.list("TagList") {
            for tag in (0..list.len()).filter_map(|i| name2tag.get(list.str(i)?)) {
                add_tag(*tag);
            }
        }
        for (tag, rarities) in &special_table {
            if rarities.contains(&rarity) {
                add_tag(*tag);
            }
        }
        match record.i64("Position") {
            Some(1) => add_tag(9),
            Some(2) => add_tag(10),
            _ => {}
        }
        if let Some(tag) = record.i64("Profession").and_then(profession_tag) {
            add_tag(tag);
        }
        let index = chars.len();
        chars.push(RecruitChar { char_id, tags });
        by_rarity[rarity as usize].push(index);
    }

    let candidate_tags: BTreeSet<i64> = chars
        .iter()
        .flat_map(|character| character.tags.iter().copied())
        .collect();
    if tag_ids.len() < TAG_COUNT
        || chars.is_empty()
        || rarity_table.is_empty()
        || special_table.is_empty()
    {
        return Err(RuleError::bad_request("公开招募候选数据不完整"));
    }
    Ok(RecruitData {
        chars,
        max_minutes,
        by_rarity,
        rarity_table,
        special_table,
        candidate_tags: candidate_tags.into_iter().collect(),
    })
}

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn bounded(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        let bound = bound as u64;
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let value = crate::random::next_u64(&mut self.state);
            if value >= threshold {
                return (value % bound) as usize;
            }
        }
    }

    fn weighted(&mut self, weights: &[(i64, f64)]) -> i64 {
        let total: f64 = weights.iter().map(|(_, weight)| *weight).sum();
        let mut point = crate::random::next_f64(&mut self.state) * total;
        for (key, weight) in weights {
            if point < *weight {
                return *key;
            }
            point -= *weight;
        }
        weights.last().map(|(key, _)| *key).unwrap_or(0)
    }

    fn sample<T: Clone>(&mut self, items: &[T], k: usize) -> Vec<T> {
        let mut pool = items.to_vec();
        let take = k.min(pool.len());
        for index in 0..take {
            let swap = index + self.bounded(pool.len() - index);
            pool.swap(index, swap);
        }
        pool.truncate(take);
        pool
    }
}

fn refresh_tags(data: &RecruitData, rng: &mut Rng) -> RuleResult<Vec<i64>> {
    let weights: [(i64, f64); 6] = [
        (5, 0.210417),
        (4, 0.523127),
        (3, 14.988323),
        (2, 79.11354),
        (1, 3.51041),
        (0, 0.554183),
    ];
    let mut tags: BTreeSet<i64> = BTreeSet::new();
    for _ in 0..128 {
        for _ in 0..10 {
            let rarity = rng.weighted(&weights).clamp(0, 5) as usize;
            let pool = &data.by_rarity[rarity];
            if pool.is_empty() {
                continue;
            }
            let index = pool[rng.bounded(pool.len())];
            for tag in &data.chars[index].tags {
                tags.insert(*tag);
            }
        }
        if tags.len() >= TAG_COUNT {
            break;
        }
    }
    if tags.len() < TAG_COUNT {
        tags.extend(data.candidate_tags.iter().copied());
    }
    RuleError::reject_if(tags.len() < TAG_COUNT, "可公开招募标签不足五个")?;
    let pool: Vec<i64> = tags.into_iter().collect();
    let mut picked = rng.sample(&pool, TAG_COUNT);
    picked.sort();
    Ok(picked)
}

fn rarity_range(data: &RecruitData, minutes: i64, selected: &[i64]) -> RuleResult<(i64, i64)> {
    let range = data
        .rarity_table
        .get(&minutes).copied().or_bad_request("内容包缺少该招募时长的稀有度配置")?;
    let special_rarity = selected
        .iter()
        .filter_map(|tag| {
            data.special_table
                .get(tag)
                .and_then(|rarities| rarities.iter().max())
                .copied()
        })
        .max();
    if minutes == data.max_minutes {
        return match special_rarity {
            Some(rarity) => Ok((rarity, rarity)),
            None => Ok(range),
        };
    }
    Ok((
        range.0,
        special_rarity.map_or(range.1, |rarity| range.1.max(rarity)),
    ))
}

/// 优先满足完整组合；无解时只放弃必须舍弃的标签。
fn generate_valid_tags(
    data: &RecruitData,
    rng: &mut Rng,
    duration: i64,
    tag_list: &[i64],
) -> RuleResult<(String, Vec<i64>)> {
    let minutes = duration / 60;
    // 仅满时长保留特殊标签；普通标签不预先随机舍弃。
    let selected: Vec<i64> = if minutes == data.max_minutes
        || !tag_list.iter().any(|tag| data.special_table.contains_key(tag))
    {
        tag_list.to_vec()
    } else {
        let count = rng.bounded(tag_list.len().min(MAX_SELECTED_TAGS) + 1);
        let special_draw = rng.sample(tag_list, count);
        tag_list
            .iter()
            .copied()
            .filter(|tag| !data.special_table.contains_key(tag) || special_draw.contains(tag))
            .collect()
    };
    let (start, end) = rarity_range(data, minutes, &selected)?;
    let mut by_hits = vec![Vec::new(); selected.len() + 1];
    for rarity in start.max(0)..=end.min(5) {
        for &index in &data.by_rarity[rarity as usize] {
            let candidate = &data.chars[index];
            let hits = selected.iter().filter(|tag| candidate.tags.contains(tag)).count();
            by_hits[hits].push((rarity, index));
        }
    }
    let (hits, candidates) = by_hits
        .iter()
        .enumerate()
        .rev()
        .find(|(_, candidates)| !candidates.is_empty()).or_bad_request("内容包缺少该时长可招募的干员")?;
    let char_index = if hits == 0 {
        // 无保留标签时仍按普通无词条的稀有度权重选取。
        let weights = [5.0, 15.0, 77.0, 2.0, 1.0, 1.0];
        let choices: Vec<_> = (start.max(0)..=end.min(5))
            .filter(|rarity| !data.by_rarity[*rarity as usize].is_empty())
            .map(|rarity| (rarity, weights[rarity as usize]))
            .collect();
        let rarity = rng.weighted(&choices);
        let pool = &data.by_rarity[rarity as usize];
        pool[rng.bounded(pool.len())]
    } else {
        candidates[rng.bounded(candidates.len())].1
    };
    let picked = &data.chars[char_index];
    let dropped = tag_list
        .iter()
        .copied()
        .filter(|tag| !selected.contains(tag) || !picked.tags.contains(tag))
        .collect();
    Ok((picked.char_id.clone(), dropped))
}

fn read_slot_i64(state: &mut PlayerState, slot_id: i64, field: &str) -> Option<i64> {
    state.get_i64(&["recruit", "normal", "slots", &slot_id.to_string(), field])
}

fn write_slot_i64(state: &mut PlayerState, slot_id: i64, field: &str, value: i64) -> RuleResult<bool> {
    Ok(state.set_i64(&["recruit", "normal", "slots", &slot_id.to_string(), field], value)?)
}

fn write_slot_value(state: &mut PlayerState, slot_id: i64, field: &str, value: Value) -> RuleResult<bool> {
    Ok(state.set_value(&["recruit", "normal", "slots", &slot_id.to_string(), field], value)?)
}

fn slot_exists(state: &mut PlayerState, slot_id: i64) -> bool {
    state.contains(&["recruit", "normal", "slots", &slot_id.to_string()])
}

fn read_slot_tags(state: &mut PlayerState, slot_id: i64) -> Vec<i64> {
    state.get(&["recruit", "normal", "slots", &slot_id.to_string(), "tags"])
        .unwrap_or_default().array_items().filter_map(Value::as_i64).collect()
}

fn read_select_tags(state: &mut PlayerState, slot_id: i64) -> Vec<i64> {
    state.get(&["recruit", "normal", "slots", &slot_id.to_string(), "selectTags"])
        .unwrap_or_default().array_items().filter_map(|item| item.field_i64("tagId")).collect()
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedSelection {
    char_id: String,
    filter_tags: Vec<i64>,
    // 旧槽在开招时已推进日周常任务，升级后不能重复入账。
    #[serde(default)]
    periodic_mission_pending: bool,
}

fn planned_selection(state: &mut PlayerState, slot_id: i64) -> RuleResult<Option<SavedSelection>> {
    crate::ext::ext_read(state, &["recruit", "normalSelections", &slot_id.to_string()])
}

fn publish_selected_tags(state: &mut PlayerState, slot_id: i64) -> RuleResult<bool> {
    let selection = some_or!(planned_selection(state, slot_id)?, return Ok(false));
    let tags: Vec<_> = read_select_tags(state, slot_id)
        .into_iter()
        .map(|tag| json!({ "tagId": tag, "pick": i64::from(!selection.filter_tags.contains(&tag)) }))
        .collect();
    write_slot_value(state, slot_id, "selectTags", json!(tags))
}

fn complete_normal_slot(state: &mut PlayerState, slot_id: i64) -> RuleResult<bool> {
    let changed = write_slot_i64(state, slot_id, "state", 3)?;
    Ok(publish_selected_tags(state, slot_id)? | changed)
}

fn write_empty_slot(state: &mut PlayerState, slot_id: i64, tags: &[i64]) -> RuleResult<bool> {
    let cleared = crate::ext::ext_remove(state, &["recruit", "normalSelections", &slot_id.to_string()])?;
    Ok(write_slot(state, slot_id, tags, Vec::new(), None)? | cleared)
}

fn write_slot(
    state: &mut PlayerState, slot_id: i64, tags: &[i64], selected: Vec<Value>, timing: Option<(i64, i64)>,
) -> RuleResult<bool> {
    let (status, start, duration, finish) = match timing {
        Some((start, duration)) => (2, start, duration, start.saturating_add(duration)),
        None => (1, -1, -1, -1),
    };
    let key = slot_id.to_string();
    let path = |field: &'static str| ["recruit", "normal", "slots", key.as_str(), field];
    let mut changed = false;
    for (field, value) in [
        ("state", status), ("startTs", start), ("maxFinishTs", finish),
        ("realFinishTs", finish), ("durationInSec", duration),
    ] {
        changed |= state.set_i64(&path(field), value)?;
    }
    changed |= state.set_value(&path("selectTags"), Value::Array(selected))?;
    changed |= state.set_value(&path("tags"), json!(tags))?;
    Ok(changed)
}

pub(crate) fn mark_initial_tags_pending(state: &mut PlayerState) -> RuleResult {
    crate::ext::ext_set_i64(state, INITIAL_TAGS_PENDING, 1)?;
    Ok(())
}

fn native_initial_tags(package: &Package, data: &RecruitData) -> Option<Vec<i64>> {
    let row = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?;
    let list = row.list("InitRecruitTagList")?;
    if list.len() != TAG_COUNT { return None }
    let tags: Vec<i64> = (0..list.len()).map(|i| {
        list.i64(i).filter(|tag| data.candidate_tags.contains(tag))
    }).collect::<Option<_>>()?;
    (tags.iter().collect::<BTreeSet<_>>().len() == tags.len()).then_some(tags)
}

pub fn sync_normal_gacha(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    seed: u64,
) -> RuleResult<bool> {
    let mut changed = false;
    if let Some(package) = package {
        let rules = slot_rules::rules(package);
        let gates = rules.as_ref().as_deref().unwrap_or_default();
        let initial_gate = match gates.first() {
            Some(slot_rules::Gate::StagePassed { id })
                if crate::ext::ext_get_i64(state, INITIAL_TAGS_PENDING) == Some(1) => Some(id.as_str()),
            _ => None,
        };
        let unlocked: Vec<_> = gates.iter().enumerate().filter_map(|(index, gate)| {
            let id = i64::try_from(index).ok()?;
            (matches!(read_slot_i64(state, id, "state"), None | Some(0))
                && check_recruit_slot_unlock(state, package, gate, id).is_ok())
                .then_some((id, matches!(gate, slot_rules::Gate::StagePassed { id }
                    if Some(id.as_str()) == initial_gate)))
        }).collect();
        if !unlocked.is_empty() {
            let data = load(package)?;
            let initial_tags = initial_gate.and_then(|_| native_initial_tags(package, &data));
            let mut initialized = false;
            let mut rng = Rng::new(seed);
            for (id, first) in unlocked {
                let tags = match (first, &initial_tags) {
                    (true, Some(tags)) => tags.clone(),
                    _ => refresh_tags(&data, &mut rng)?,
                };
                changed |= write_empty_slot(state, id, &tags)?;
                initialized |= first;
            }
            if initialized {
                changed |= crate::ext::ext_remove(state, INITIAL_TAGS_PENDING)?;
            }
        }
    }
    for raw_key in state
        .object_keys(&["recruit", "normal", "slots"])
        .unwrap_or_default()
    {
        let Ok(slot_id) = raw_key.parse::<i64>() else {
            continue;
        };
        let slot_state = read_slot_i64(state, slot_id, "state");
        let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
        if matches!(slot_state, Some(2 | 3)) && finish_at >= 0 && finish_at <= now {
            changed |= complete_normal_slot(state, slot_id)?;
        }
    }
    Ok(changed)
}

pub fn cancel_normal_gacha(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    seed: u64,
) -> RuleResult<Vec<i64>> {
    check_slot_state(state, slot_id, &[2, 3])?;
    let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
    let complete = read_slot_i64(state, slot_id, "state") == Some(3);
    RuleError::reject_if(!complete && (finish_at < 0 || now < 0), "招募槽位时间无效")?;
    if complete || finish_at <= now {
        complete_normal_slot(state, slot_id)?;
        return Ok(read_slot_tags(state, slot_id));
    }
    draw_empty_slot(state, package, slot_id, seed)
}

fn completed_hire_slot_level(slot: &Value) -> i64 {
    if slot.field_str("roomId") != Some("HIRE") {
        return 0;
    }
    let level = slot["level"].i64_or_zero();
    let slot_state = slot["state"].i64_or_zero();
    crate::construction::completed_slot_level(slot_state, level)
}

fn hire_room_level(state: &mut PlayerState) -> i64 {
    let slots = some_or!(state.get(&["building", "roomSlots"]), return 0);
    let map = some_or!(slots.as_object(), return 0);
    map.values().map(completed_hire_slot_level).max().unwrap_or(0)
}

pub fn buy_recruit_slot(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    seed: u64,
) -> RuleResult<Vec<i64>> {
    if slot_exists(state, slot_id) {
        check_slot_state(state, slot_id, &[0, 1])?;
        // 已购买的空闲槽幂等返回；不重新检查解锁条件，也不生成或套用新标签。
        if read_slot_i64(state, slot_id, "state") == Some(1) {
            return Ok(read_slot_tags(state, slot_id));
        }
    }
    let rules = slot_rules::rules(package);
    let slots = rules.as_ref().as_ref().or_internal("内容包缺少可确认的公开招募槽位解锁条件")?;
    let gate = usize::try_from(slot_id).ok().and_then(|index| slots.get(index))
        .ok_or_else(|| RuleError::bad_request(format!("未知招募位: {slot_id}")))?;
    check_recruit_slot_unlock(state, package, gate, slot_id)?;
    let existing = state
        .object_keys(&["recruit", "normal", "slots"])
        .map(|keys| keys.len() as i64)
        .unwrap_or(0);
    if slot_id < 0 || slot_id > existing {
        return Err(RuleError::bad_request(format!("未知招募位: {slot_id}")));
    }
    draw_empty_slot(state, package, slot_id, seed)
}

fn draw_empty_slot(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    seed: u64,
) -> RuleResult<Vec<i64>> {
    let tags = refresh_tags(&load(package)?, &mut Rng::new(seed))?;
    write_empty_slot(state, slot_id, &tags)?;
    Ok(tags)
}

fn check_recruit_slot_unlock(
    state: &mut PlayerState,
    package: &Package,
    gate: &slot_rules::Gate,
    slot_id: i64,
) -> RuleResult {
    match gate {
        slot_rules::Gate::StagePassed { id } => {
            if !stage_cleared(state, id) {
                let code = package.record(STAGE_TABLE, STAGES_CONTAINER, id)
                    .and_then(|stage| stage.str("Code"))
                    .unwrap_or(id);
                return Err(RuleError::bad_request(format!("通关 {code} 后解锁招募位: {slot_id}")));
            }
        }
        slot_rules::Gate::OfficeCompletedLevel { level: need } => {
            let level = hire_room_level(state);
            if level < *need {
                return Err(RuleError::bad_request(format!(
                    "人力办公室 {need} 级后解锁招募位: {slot_id}（当前 {level} 级）"
                )));
            }
        }
    }
    Ok(())
}

fn check_slot_state(state: &mut PlayerState, slot_id: i64, allowed: &[i64]) -> RuleResult {
    // Existing slots remain operable even when the resource version changes.
    // 新槽位的条件由当前内容包提供。
    if slot_id < 0 || !slot_exists(state, slot_id) {
        return Err(RuleError::bad_request(format!("招募槽位 {slot_id} 不存在")));
    }
    if !read_slot_i64(state, slot_id, "state").is_some_and(|value| allowed.contains(&value)) {
        return Err(RuleError::bad_request("招募槽位当前状态不允许此操作"));
    }
    Ok(())
}

fn check_recruit_balance(state: &mut PlayerState, field: &str, count: i64, name: &str) -> RuleResult {
    if state.get_i64_or_zero(&["status", field]) < count {
        return Err(RuleError::bad_request(format!("物品不足：{name}")));
    }
    Ok(())
}

// CalcCommonRecruitBuildCost 累加时长和标签数的价格。FBO 会省略为零的价格字段。
fn normal_recruit_price(package: &Package, duration: i64, tag_count: usize) -> RuleResult<i64> {
    let pool = package
        .root_record(GACHA_TABLE, GACHA_CLASS)
        .and_then(|root| root.table("RecruitPool")).or_bad_request("内容包缺少公开招募配置")?;
    let constants = pool.table("RecruitConstants").or_bad_request("内容包缺少公开招募常量")?;
    let max_minutes = constants.i64_or_zero("MaxRecruitTime");
    if duration < MIN_RECRUIT_SECONDS || duration % 60 != 0 || duration / 60 > max_minutes {
        return Err(RuleError::bad_request("公开招募时长不在允许范围内"));
    }
    let times = pool.list("RecruitTimeTable").or_bad_request("内容包缺少公开招募时间档位")?;
    let time_price = times.records()
        .find(|entry| entry.i64("TimeLength") == Some(duration / 60))
        .map(|entry| entry.i64_or_zero("RecruitPrice")).or_bad_request("公开招募时长不在允许档位内")?;
    let prices = constants.list("TagPriceList").or_bad_request("内容包缺少公开招募标签价格")?;
    let tag_price = prices.records()
        .find(|entry| entry.i64_or_zero("Key") == tag_count as i64)
        .map(|entry| entry.i64_or_zero("Value")).or_bad_request("内容包缺少该标签数的招募价格")?;
    RuleError::reject_if(time_price < 0 || tag_price < 0, "公开招募价格配置无效")?;
    time_price.checked_add(tag_price).or_bad_request("公开招募价格溢出")
}

pub fn normal_gacha(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    tag_list: &[i64],
    duration: i64,
    seed: u64,
) -> RuleResult<Vec<i64>> {
    check_slot_state(state, slot_id, &[1])?;
    if tag_list.len() > MAX_SELECTED_TAGS
        || tag_list.iter().copied().collect::<BTreeSet<_>>().len() != tag_list.len()
    {
        return Err(RuleError::bad_request("公开招募最多选择三个不重复标签"));
    }
    let available = read_slot_tags(state, slot_id);
    RuleError::reject_if(tag_list.iter().any(|tag| !available.contains(tag)), "所选标签不属于当前招募槽位")?;
    let gold = normal_recruit_price(package, duration, tag_list.len())?;
    RuleError::reject_if(now < 0 || now.checked_add(duration).is_none(), "公开招募时间无效")?;
    check_recruit_balance(state, "recruitLicense", 1, "招聘许可")?;
    check_recruit_balance(state, "gold", gold, "龙门币")?;
    let data = load(package)?;
    let mut rng = Rng::new(seed);
    let tags = refresh_tags(&data, &mut rng)?;
    let (char_id, filter_tags) = generate_valid_tags(&data, &mut rng, duration, tag_list)?;
    dtnext_rules_core::item::debit_gold(state, package, now, gold)?;
    let select: Vec<Value> = tag_list
        .iter()
        .map(|tag| json!({ "tagId": tag, "pick": 0 }))
        .collect();
    write_slot(state, slot_id, &tags, select, Some((now, duration)))?;
    crate::ext::ext_write(
        state,
        &["recruit", "normalSelections", &slot_id.to_string()],
        &SavedSelection {
            char_id,
            filter_tags,
            periodic_mission_pending: true,
        },
    )?;
    Resource::of("TKT_RECRUIT", RECRUIT_LICENSE_ID, None).debit(state, Some((package, now)), "招聘许可", 1)?;
    dtnext_rules_core::mission::on_recruit_start(state, package)?;
    Ok(tags)
}

pub fn boost_normal_gacha(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slot_id: i64,
) -> RuleResult {
    check_slot_state(state, slot_id, &[2, 3])?;
    let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
    RuleError::reject_if(finish_at < 0 || now < 0, "招募槽位为空或招募未开始")?;
    // 不要求客户端先调用 sync；已经自然完成或已加急的招募不能重复扣许可。
    if finish_at <= now {
        complete_normal_slot(state, slot_id)?;
        return Ok(());
    }
    check_slot_state(state, slot_id, &[2])?;
    check_recruit_balance(state, "instantFinishTicket", 1, "加急许可")?;
    write_slot_i64(state, slot_id, "realFinishTs", now)?;
    complete_normal_slot(state, slot_id)?;
    Resource::of("TKT_INST_FIN", INSTANT_TICKET_ID, None).debit(state, None, "加急许可", 1)?;
    if let Some(package) = package {
        dtnext_rules_core::mission::on_recruit_accelerated(state, package)?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct FinishOutcome {
    pub char_get: CharGetOutcome,
    pub finished_medals: Vec<String>,
}

pub fn finish_normal_gacha(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    seed: u64,
) -> RuleResult<FinishOutcome> {
    check_slot_state(state, slot_id, &[2, 3])?;
    let start_ts = read_slot_i64(state, slot_id, "startTs").unwrap_or(-1);
    let duration = read_slot_i64(state, slot_id, "durationInSec").unwrap_or(-1);
    let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
    RuleError::reject_if(start_ts < 0 || duration < 0 || finish_at < 0, "招募槽位为空或招募未开始")?;
    RuleError::reject_if(finish_at > now, "招募尚未完成（请等待或用加急许可加速）")?;
    let planned = planned_selection(state, slot_id)?;
    let periodic_pending = planned.as_ref().is_some_and(|saved| saved.periodic_mission_pending);
    let data = load(package)?;
    let mut rng = Rng::new(seed);
    let char_id = match planned {
        // 已确定的干员不随换包重抽，缺少有效结果时才根据所选标签补选。
        Some(selection) if selection.char_id.starts_with("char_") => selection.char_id,
        _ => generate_valid_tags(&data, &mut rng, duration, &read_select_tags(state, slot_id))?.0,
    };
    let tags = refresh_tags(&data, &mut rng)?;
    write_empty_slot(state, slot_id, &tags)?;
    let char_get = grant_public_recruit(state, package, now, &char_id)?;
    dtnext_rules_core::mission::on_recruit_finished(state, package, now, periodic_pending)?;
    let finished_medals = crate::medal_progress::record_recruit_medals(state, package, now)?;
    Ok(FinishOutcome {
        char_get,
        finished_medals,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshOutcome {
    /// Some(扣减后的剩余次数) 表示确实消耗了一次人脉；None 表示未刷新。
    pub stock: Option<i64>,
    recruit_only: Option<recruit_only::GuaranteeUse>,
}

impl RefreshOutcome {
    pub fn guaranteed_tag(&self) -> Option<i64> {
        self.recruit_only
            .as_ref()
            .map(recruit_only::GuaranteeUse::tag_id)
    }
}

pub fn refresh_normal_tags_at(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    now: i64,
    seed: u64,
) -> RuleResult<RefreshOutcome> {
    check_slot_state(state, slot_id, &[1])?;
    let clock = crate::accrue::building_clock(state);
    let elapsed_at = now.max(clock.unwrap_or(now));
    if clock.is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), elapsed_at)?;
    }
    let outcome = refresh_normal_tags_impl(state, package, slot_id, now, seed)?;
    if clock.is_some() && outcome.stock.is_some() && crate::accrue::HIRE_IDLE_MOOD.enabled(state) {
        crate::recompute_char_scales_at(state, Some(package), elapsed_at)?;
    } else if clock.is_some() {
        crate::accrue::refresh_hire_timeline(state, package, elapsed_at)?;
    }
    Ok(outcome)
}

fn refresh_normal_tags_impl(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    now: i64,
    seed: u64,
) -> RuleResult<RefreshOutcome> {
    let unchanged = RefreshOutcome { stock: None, recruit_only: None };
    let mut rooms = some_or!(state.object_keys(&["building", "rooms", "HIRE"]), return Ok(unchanged));
    rooms.sort();
    let mut staffed_room = None;
    let mut completed_room = None;
    for room in rooms {
        let slot = some_or!(state.get(&["building", "roomSlots", room.as_str()]), continue);
        let staffed = slot["charInstIds"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item.as_i64().is_some_and(|id| id > 0)));
        if staffed {
            staffed_room = Some(room);
            break;
        }
        if completed_room.is_none() && completed_hire_slot_level(&slot) > 0 {
            completed_room = Some(room);
        }
    }
    // 旧导入可能有多间 HIRE：原驻员房仍优先，空房只提供已赚库存的后备入口。
    let room = some_or!(staffed_room.or(completed_room), return Ok(unchanged));
    let stock_path = ["building", "rooms", "HIRE", room.as_str(), "refreshCount"];
    let current = state.get_i64_or_zero(&stock_path);
    if current <= 0 {
        return Ok(unchanged);
    }
    let data = load(package)?;
    let mut rng = Rng::new(seed);
    let mut tags = refresh_tags(&data, &mut rng)?;
    let recruit_only = recruit_only::guarantee(state, package, now, &data, &mut rng, &mut tags);
    state.set_i64(&stock_path, current - 1)?;
    write_slot_value(state, slot_id, "tags", json!(tags))?;
    if let Some(used) = &recruit_only {
        used.apply(state)?;
    }
    Ok(RefreshOutcome { stock: Some(current - 1), recruit_only })
}
