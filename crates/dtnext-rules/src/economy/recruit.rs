//! 公开招募遵循客户端 PlayerRecruit 和 RecruitBuildConfigStateBean。
//! 开始时固定干员和划词结果，完成或加急后才投影 selectTags.pick。
//! HIRE 撤员只停止生产联络次数，已存次数仍可刷新标签。

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTERS};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::{GACHA_TABLE, GACHA_CLASS};
use dtnext_rules_core::item::Resource;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::char_grant::{grant_public_recruit, CharGetOutcome};
use crate::RuleError;

mod slot_rules;

mod recruit_only;
pub use recruit_only::{
    has_open_entry as recruit_only_entry_open, refresh as refresh_recruit_only,
};

const GACHA_TAGS: &str = "GachaTags";
const GACHA_RARITY_TABLE: &str = "RecruitRarityTable";
const GACHA_SPECIAL_TABLE: &str = "SpecialTagRarityTable";
const GACHA_DETAIL: &str = "RecruitDetail";
/// 招聘许可 / 加急许可的 item id。
const RECRUIT_LICENSE_ID: &str = "7001";
const INSTANT_TICKET_ID: &str = "7002";
/// 单槽刷新标签数。
const TAG_COUNT: usize = 5;
/// 客户端 RecruitBuildConfigStateBean.MIN_BUILD_TIME / MAX_TAG_SELECT_NUM。
const MIN_RECRUIT_SECONDS: i64 = 3_600;
const MAX_SELECTED_TAGS: usize = 3;

/// 从本次请求的内容包解析出的公开招募数据。
struct RecruitChar {
    char_id: String,
    tags: Vec<i64>,
}

struct RecruitData {
    tag_name: BTreeMap<i64, String>,
    chars: Vec<RecruitChar>,
    by_rarity: Vec<Vec<usize>>,
    rarity_table: BTreeMap<i64, (i64, i64)>,
    special_table: BTreeMap<i64, Vec<i64>>,
    candidate_tags: Vec<i64>,
}

/// 去掉文本里的标签（形如 <@rc.em>...</>），返回可见文本。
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

/// 解析 RecruitDetail：按星级段收集「可招募干员名 → 星级索引」。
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

/// 内容包可省略枚举字典；ProfessionCategory 位标志仍是客户端固定协议。
fn profession_tag(mask: i64) -> Option<i64> {
    match mask {
        1 => Some(1),   // WARRIOR
        2 => Some(2),   // SNIPER
        4 => Some(3),   // TANK
        8 => Some(4),   // MEDIC
        16 => Some(5),  // SUPPORT
        32 => Some(6),  // CASTER
        64 => Some(7),  // SPECIAL
        512 => Some(8), // PIONEER
        _ => None,
    }
}

fn load(package: &Package) -> Result<RecruitData, RuleError> {
    let mut tag_name = BTreeMap::new();
    let mut name2tag: BTreeMap<String, i64> = BTreeMap::new();
    let mut rarity_table = BTreeMap::new();
    let mut special_table = BTreeMap::new();
    let mut recruitable = BTreeMap::new();
    let root = package
        .root_record(GACHA_TABLE, GACHA_CLASS)
        .ok_or_else(|| RuleError::bad_request("内容包缺少公开招募配置"))?;
    if let Some(tags) = root.list(GACHA_TAGS) {
        for index in 0..tags.len() {
            let Some(tag) = tags.table(index) else {
                continue;
            };
            let Some(id) = tag.i64("TagId") else {
                continue;
            };
            // 内容包末尾两项是男性/女性干员标签，不参与公开招募。
            if id == 1012 || id == 1013 {
                continue;
            }
            let Some(name) = tag.str("TagName") else {
                continue;
            };
            tag_name.insert(id, name.to_string());
            name2tag.insert(name.to_string(), id);
        }
    }
    if let Some(entries) = root.list(GACHA_RARITY_TABLE) {
        for index in 0..entries.len() {
            let Some(entry) = entries.table(index) else {
                continue;
            };
            let Some(minutes) = entry.i64("Key") else {
                continue;
            };
            let Some(value) = entry.table("Value") else {
                continue;
            };
            let start = value.i64("RarityStart").unwrap_or(0);
            let end = value.i64("RarityEnd").unwrap_or(0);
            rarity_table.insert(minutes, (start, end));
        }
    }
    if let Some(entries) = root.list(GACHA_SPECIAL_TABLE) {
        for index in 0..entries.len() {
            let Some(entry) = entries.table(index) else {
                continue;
            };
            let Some(tag) = entry.i64("Key") else {
                continue;
            };
            let mut rarities = Vec::new();
            if let Some(list) = entry.list("Value") {
                for item in 0..list.len() {
                    if let Some(value) = list.i64(item) {
                        rarities.push(value);
                    }
                }
            }
            if !rarities.is_empty() {
                special_table.insert(tag, rarities);
            }
        }
    }
    if let Some(detail) = root.str(GACHA_DETAIL) {
        recruitable = parse_recruitable(detail);
    }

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
        let Some(record) = package.record(CHARACTER_TABLE, CHARACTERS, &char_id) else {
            continue;
        };
        // 招募说明文本用的是客户端本地化名（中文），机器人/联动干员则是英文名；
        // 因此同时接受 Name 与 Appellation 两种键。
        if record.bool("IsNotObtainable") == Some(true) {
            continue;
        }
        let rarity = record.i64("Rarity").unwrap_or(0);
        let name = record.str("Name");
        let appellation = record.str("Appellation");
        let matched = name
            .into_iter()
            .chain(appellation)
            .any(|candidate| recruitable.get(candidate) == Some(&rarity));
        if !matched || !(0..=5).contains(&rarity) {
            continue;
        }
        let mut tags: Vec<i64> = Vec::new();
        if let Some(list) = record.list("TagList") {
            for index in 0..list.len() {
                let Some(name) = list.str(index) else {
                    continue;
                };
                if let Some(tag) = name2tag.get(name) {
                    if !tags.contains(tag) {
                        tags.push(*tag);
                    }
                }
            }
        }
        if rarity == 5 && !tags.contains(&11) {
            tags.push(11);
        }
        if rarity == 4 && !tags.contains(&14) {
            tags.push(14);
        }
        match record.i64("Position") {
            Some(1) if !tags.contains(&9) => tags.push(9),
            Some(2) if !tags.contains(&10) => tags.push(10),
            _ => {}
        }
        if let Some(profession) = record
            .i64("Profession")
            .and_then(profession_tag)
        {
            if !tags.contains(&profession) {
                tags.push(profession);
            }
        }
        let index = chars.len();
        chars.push(RecruitChar { char_id, tags });
        by_rarity[rarity as usize].push(index);
    }

    let candidate_tags: BTreeSet<i64> = chars
        .iter()
        .flat_map(|character| character.tags.iter().copied())
        .collect();
    if tag_name.len() < TAG_COUNT
        || chars.is_empty()
        || rarity_table.is_empty()
        || special_table.is_empty()
    {
        return Err(RuleError::bad_request("公开招募候选数据不完整"));
    }
    Ok(RecruitData {
        tag_name,
        chars,
        by_rarity,
        rarity_table,
        special_table,
        candidate_tags: candidate_tags.into_iter().collect(),
    })
}

/// 调用方提供种子的 SplitMix64 随机源。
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

    /// 按权重抽一个 key（有放回）。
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

    /// 无放回抽 k 个（洗牌取前 k）。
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

/// 刷新一组标签（参考实现 RecruitTools.refreshTagList）。
fn refresh_tags(data: &RecruitData, rng: &mut Rng) -> Result<Vec<i64>, RuleError> {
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
    if tags.len() < TAG_COUNT {
        return Err(RuleError::bad_request("可公开招募标签不足五个"));
    }
    let pool: Vec<i64> = tags.into_iter().collect();
    let mut picked = rng.sample(&pool, TAG_COUNT);
    picked.sort();
    Ok(picked)
}

/// 按内容包时长表取稀有度，并扩展有效特殊标签对应的稀有度。
fn rarity_range(
    data: &RecruitData,
    minutes: i64,
    selected: &[i64],
) -> Result<(i64, i64), RuleError> {
    let range = data
        .rarity_table
        .get(&minutes)
        .copied()
        .ok_or_else(|| RuleError::bad_request("内容包缺少该招募时长的稀有度配置"))?;
    let special_rarity = selected
        .iter()
        .filter_map(|tag| {
            data.special_table
                .get(tag)
                .and_then(|rarities| rarities.iter().max())
                .copied()
        })
        .max();
    if minutes == 540 {
        return match special_rarity {
            Some(rarity) => Ok((rarity, rarity)),
            None => Ok((range.0, range.1.min(4))),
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
) -> Result<(String, Vec<i64>), RuleError> {
    let minutes = duration / 60;
    // 不到九小时保留原有特殊标签掉落行为；普通标签不再预先随机舍弃。
    let selected: Vec<i64> = if minutes == 540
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
        .find(|(_, candidates)| !candidates.is_empty())
        .ok_or_else(|| RuleError::bad_request("内容包缺少该时长可招募的干员"))?;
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

fn slot_field(slot_id: i64, field: &str) -> (String, String) {
    (slot_id.to_string(), field.to_string())
}

fn read_slot_i64(state: &mut PlayerState, slot_id: i64, field: &str) -> Option<i64> {
    let (key, field) = slot_field(slot_id, field);
    state.get_i64(&["recruit", "normal", "slots", key.as_str(), field.as_str()])
}

fn write_slot_i64(
    state: &mut PlayerState,
    slot_id: i64,
    field: &str,
    value: i64,
) -> Result<bool, RuleError> {
    let (key, field) = slot_field(slot_id, field);
    Ok(state.set_i64(
        &["recruit", "normal", "slots", key.as_str(), field.as_str()],
        value,
    )?)
}

fn write_slot_value(
    state: &mut PlayerState,
    slot_id: i64,
    field: &str,
    value: Value,
) -> Result<bool, RuleError> {
    let (key, field) = slot_field(slot_id, field);
    Ok(state.set_value(
        &["recruit", "normal", "slots", key.as_str(), field.as_str()],
        value,
    )?)
}

fn slot_exists(state: &mut PlayerState, slot_id: i64) -> bool {
    let (key, _) = slot_field(slot_id, "");
    state.contains(&["recruit", "normal", "slots", key.as_str()])
}

fn read_slot_tags(state: &mut PlayerState, slot_id: i64) -> Vec<i64> {
    let (key, field) = slot_field(slot_id, "tags");
    state
        .get(&["recruit", "normal", "slots", key.as_str(), field.as_str()])
        .and_then(|value| value.as_array().cloned())
        .map(|items| items.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

fn read_select_tags(state: &mut PlayerState, slot_id: i64) -> Vec<i64> {
    let key = slot_id.to_string();
    state
        .get(&["recruit", "normal", "slots", &key, "selectTags"])
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.get("tagId").and_then(Value::as_i64))
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecruitSelection {
    pub char_id: String,
    pub filter_tags: Vec<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecruitStartRecord {
    pub tags: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<RecruitSelection>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedSelection {
    #[serde(flatten)]
    selection: RecruitSelection,
    // 旧槽在开招时已推进日周常任务，升级后不能重复入账。
    #[serde(default)]
    periodic_mission_pending: bool,
}

fn planned_selection(state: &mut PlayerState, slot_id: i64) -> Option<SavedSelection> {
    crate::ext::ext_get(state, &["recruit", "normalSelections", &slot_id.to_string()])
        .and_then(|value| serde_json::from_value(value).ok())
}

fn publish_selected_tags(state: &mut PlayerState, slot_id: i64) -> Result<bool, RuleError> {
    let Some(SavedSelection { selection, .. }) = planned_selection(state, slot_id) else {
        return Ok(false);
    };
    let tags: Vec<_> = read_select_tags(state, slot_id)
        .into_iter()
        .map(|tag| json!({ "tagId": tag, "pick": i64::from(!selection.filter_tags.contains(&tag)) }))
        .collect();
    write_slot_value(state, slot_id, "selectTags", json!(tags))
}

fn complete_normal_slot(state: &mut PlayerState, slot_id: i64) -> Result<bool, RuleError> {
    let changed = write_slot_i64(state, slot_id, "state", 3)?;
    Ok(publish_selected_tags(state, slot_id)? | changed)
}

/// 写空槽（cancel / buy 建槽 / finish 重置共用）。
fn write_empty_slot(
    state: &mut PlayerState,
    slot_id: i64,
    tags: &[i64],
) -> Result<bool, RuleError> {
    let mut changed = false;
    changed |= crate::ext::ext_remove(state, &["recruit", "normalSelections", &slot_id.to_string()])?;
    changed |= write_slot_i64(state, slot_id, "state", 1)?;
    changed |= write_slot_i64(state, slot_id, "startTs", -1)?;
    changed |= write_slot_i64(state, slot_id, "maxFinishTs", -1)?;
    changed |= write_slot_i64(state, slot_id, "realFinishTs", -1)?;
    changed |= write_slot_i64(state, slot_id, "durationInSec", -1)?;
    changed |= write_slot_value(state, slot_id, "selectTags", json!([]))?;
    changed |= write_slot_value(state, slot_id, "tags", json!(tags))?;
    Ok(changed)
}

fn tags_from_record_or_draw(
    recorded: Option<&[i64]>,
    data: &RecruitData,
    rng: &mut Rng,
) -> Result<Vec<i64>, RuleError> {
    match recorded {
        Some(tags) => Ok(tags.to_vec()),
        None => refresh_tags(data, rng),
    }
}

/// 发放达到解锁条件的槽位，并推进已到期的招募。
pub fn sync_normal_gacha(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    seed: u64,
) -> Result<bool, RuleError> {
    let mut changed = false;
    if let Some(package) = package {
        let rules = slot_rules::rules(package);
        let unlocked: Vec<_> = rules.slots.iter().enumerate()
            .filter_map(|(index, gate)| {
                let id = i64::try_from(index).ok()?;
                (matches!(read_slot_i64(state, id, "state"), None | Some(0))
                    && check_recruit_slot_unlock(state, package, gate, id).is_ok())
                    .then_some(id)
            })
            .collect();
        if !unlocked.is_empty() {
            let data = load(package)?;
            let mut rng = Rng::new(seed);
            for id in unlocked {
                let tags = refresh_tags(&data, &mut rng)?;
                changed |= write_empty_slot(state, id, &tags)?;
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

/// 取消招募。自然完成或已完成的槽位保留结果，不再清空。
pub fn cancel_normal_gacha(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    seed: u64,
    recorded_tags: Option<&[i64]>,
) -> Result<Vec<i64>, RuleError> {
    check_slot_state(state, slot_id, &[2, 3])?;
    let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
    if read_slot_i64(state, slot_id, "state") == Some(3) {
        complete_normal_slot(state, slot_id)?;
        return Ok(read_slot_tags(state, slot_id));
    }
    if finish_at < 0 || now < 0 {
        return Err(RuleError::bad_request("招募槽位时间无效"));
    }
    if finish_at <= now {
        complete_normal_slot(state, slot_id)?;
        return Ok(read_slot_tags(state, slot_id));
    }
    let data = load(package)?;
    let mut rng = Rng::new(seed);
    let tags = tags_from_record_or_draw(recorded_tags, &data, &mut rng)?;
    write_empty_slot(state, slot_id, &tags)?;
    Ok(tags)
}


fn completed_hire_slot_level(slot: &Value) -> i64 {
    if slot.get("roomId").and_then(Value::as_str) != Some("HIRE") {
        return 0;
    }
    let level = slot["level"].as_i64().unwrap_or(0);
    let slot_state = slot["state"].as_i64().unwrap_or(0);
    crate::construction::completed_slot_level(slot_state, level)
}

/// 办公室（HIRE）当前等级：取所有 HIRE 房间槽位的最高等级（未建为 0）。
fn hire_room_level(state: &mut PlayerState) -> i64 {
    let Some(slots) = state.get(&["building", "roomSlots"]) else {
        return 0;
    };
    let Some(map) = slots.as_object() else {
        return 0;
    };
    map.values().map(completed_hire_slot_level).max().unwrap_or(0)
}

/// 购买招募位（把槽位置为空闲；越界或未满足解锁条件 400）。
///
/// 对应版本的解锁门槛由已核实的规则配置提供，并根据客户端内容表校验。
/// 禁止覆盖招募中或可领取的槽位。
pub fn buy_recruit_slot(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    seed: u64,
    recorded_tags: Option<&[i64]>,
) -> Result<Vec<i64>, RuleError> {
    if slot_exists(state, slot_id) {
        check_slot_state(state, slot_id, &[0, 1])?;
        // 已购买的空闲槽幂等返回；不重新检查解锁条件，也不生成或套用新标签。
        if read_slot_i64(state, slot_id, "state") == Some(1) {
            return Ok(read_slot_tags(state, slot_id));
        }
    }
    let rules = slot_rules::rules(package);
    let gate = usize::try_from(slot_id).ok().and_then(|index| rules.slots.get(index))
        .ok_or_else(|| RuleError::bad_request(format!("未知招募位: {slot_id}")))?;
    check_recruit_slot_unlock(state, package, gate, slot_id)?;
    let existing = state
        .object_keys(&["recruit", "normal", "slots"])
        .map(|keys| keys.len() as i64)
        .unwrap_or(0);
    if slot_id < 0 || slot_id > existing {
        return Err(RuleError::bad_request(format!("未知招募位: {slot_id}")));
    }
    let data = load(package)?;
    let mut rng = Rng::new(seed);
    let tags = tags_from_record_or_draw(recorded_tags, &data, &mut rng)?;
    write_empty_slot(state, slot_id, &tags)?;
    Ok(tags)
}

fn check_recruit_slot_unlock(
    state: &mut PlayerState,
    package: &Package,
    gate: &slot_rules::Gate,
    slot_id: i64,
) -> Result<(), RuleError> {
    match gate {
        slot_rules::Gate::StagePassed { id } => {
            if state
                .get_i64(&["dungeon", "stages", id, "state"])
                .unwrap_or(0)
                <= dtnext_rules_core::stage::FAIL_STATE
            {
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

fn check_slot_state(
    state: &mut PlayerState,
    slot_id: i64,
    allowed: &[i64],
) -> Result<(), RuleError> {
    // Existing slots remain operable even when the resource version changes.
    // Only adding an empty slot requires a current verified policy.
    if slot_id < 0 || !slot_exists(state, slot_id) {
        return Err(RuleError::bad_request(format!("招募槽位 {slot_id} 不存在")));
    }
    if !read_slot_i64(state, slot_id, "state").is_some_and(|value| allowed.contains(&value)) {
        return Err(RuleError::bad_request("招募槽位当前状态不允许此操作"));
    }
    Ok(())
}

fn check_recruit_balance(
    state: &mut PlayerState,
    field: &str,
    count: i64,
    name: &str,
) -> Result<(), RuleError> {
    if state.get_i64(&["status", field]).unwrap_or(0) < count {
        return Err(RuleError::bad_request(format!("物品不足：{name}")));
    }
    Ok(())
}

/// 与客户端 CalcCommonRecruitBuildCost 一样，时间档位价格 + 所选标签数价格。
/// FBO 会省略值为 0 的标量；本内容包的两个价格表均为 0，不能把缺失字段当作缺配置。
fn normal_recruit_price(package: &Package, duration: i64, tag_count: usize) -> Result<i64, RuleError> {
    let pool = package
        .root_record(GACHA_TABLE, GACHA_CLASS)
        .and_then(|root| root.table("RecruitPool"))
        .ok_or_else(|| RuleError::bad_request("内容包缺少公开招募配置"))?;
    let constants = pool
        .table("RecruitConstants")
        .ok_or_else(|| RuleError::bad_request("内容包缺少公开招募常量"))?;
    let max_minutes = constants.i64("MaxRecruitTime").unwrap_or(0);
    if duration < MIN_RECRUIT_SECONDS || duration % 60 != 0 || duration / 60 > max_minutes {
        return Err(RuleError::bad_request("公开招募时长不在允许范围内"));
    }
    let times = pool
        .list("RecruitTimeTable")
        .ok_or_else(|| RuleError::bad_request("内容包缺少公开招募时间档位"))?;
    let time_price = (0..times.len())
        .filter_map(|index| times.table(index))
        .find(|entry| entry.i64("TimeLength") == Some(duration / 60))
        .map(|entry| entry.i64("RecruitPrice").unwrap_or(0))
        .ok_or_else(|| RuleError::bad_request("公开招募时长不在允许档位内"))?;
    let prices = constants
        .list("TagPriceList")
        .ok_or_else(|| RuleError::bad_request("内容包缺少公开招募标签价格"))?;
    let tag_price = (0..prices.len())
        .filter_map(|index| prices.table(index))
        .find(|entry| entry.i64("Key").unwrap_or(0) == tag_count as i64)
        .map(|entry| entry.i64("Value").unwrap_or(0))
        .ok_or_else(|| RuleError::bad_request("内容包缺少该标签数的招募价格"))?;
    if time_price < 0 || tag_price < 0 {
        return Err(RuleError::bad_request("公开招募价格配置无效"));
    }
    time_price
        .checked_add(tag_price)
        .ok_or_else(|| RuleError::bad_request("公开招募价格溢出"))
}

/// 开始招募：写槽位状态并消耗 1 张招聘许可，返回刷新出的 tags。
pub fn normal_gacha(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    tag_list: &[i64],
    duration: i64,
    seed: u64,
    recorded: Option<&RecruitStartRecord>,
) -> Result<RecruitStartRecord, RuleError> {
    check_slot_state(state, slot_id, &[1])?;
    if tag_list.len() > MAX_SELECTED_TAGS
        || tag_list.iter().copied().collect::<BTreeSet<_>>().len() != tag_list.len()
    {
        return Err(RuleError::bad_request("公开招募最多选择三个不重复标签"));
    }
    let available = read_slot_tags(state, slot_id);
    if tag_list.iter().any(|tag| !available.contains(tag)) {
        return Err(RuleError::bad_request("所选标签不属于当前招募槽位"));
    }
    let gold = normal_recruit_price(package, duration, tag_list.len())?;
    if now < 0 || now.checked_add(duration).is_none() {
        return Err(RuleError::bad_request("公开招募时间无效"));
    }
    check_recruit_balance(state, "recruitLicense", 1, "招聘许可")?;
    check_recruit_balance(state, "gold", gold, "龙门币")?;
    let data = load(package)?;
    let mut rng = Rng::new(seed);
    let record = match recorded {
        Some(record) => record.clone(),
        None => {
            let tags = refresh_tags(&data, &mut rng)?;
            let (char_id, filter_tags) = generate_valid_tags(&data, &mut rng, duration, tag_list)?;
            RecruitStartRecord { tags, selection: Some(RecruitSelection { char_id, filter_tags }) }
        }
    };
    dtnext_rules_core::item::debit_gold(state, package, now, gold)?;
    let select: Vec<Value> = tag_list
        .iter()
        .map(|tag| json!({ "tagId": tag, "pick": i64::from(record.selection.is_none()) }))
        .collect();
    write_slot_i64(state, slot_id, "state", 2)?;
    write_slot_i64(state, slot_id, "startTs", now)?;
    write_slot_i64(state, slot_id, "maxFinishTs", now.saturating_add(duration))?;
    write_slot_i64(state, slot_id, "realFinishTs", now.saturating_add(duration))?;
    write_slot_i64(state, slot_id, "durationInSec", duration)?;
    write_slot_value(state, slot_id, "selectTags", Value::Array(select))?;
    write_slot_value(state, slot_id, "tags", json!(record.tags))?;
    if let Some(selection) = &record.selection {
        crate::ext::ext_write(
            state,
            &["recruit", "normalSelections", &slot_id.to_string()],
            &SavedSelection {
                selection: selection.clone(),
                periodic_mission_pending: true,
            },
        )?;
    }
    // 招募许可由专用规则扣减，不属于 /user/useItem 允许直接使用的物品。
    Resource::of("TKT_RECRUIT", RECRUIT_LICENSE_ID, None).debit(state, Some((package, now)), "招聘许可", 1)?;
    dtnext_rules_core::mission::on_recruit_start(state, package)?;
    Ok(record)
}

/// 加急完成招募：尚未到期时消耗 1 张加急许可，到期或已加急则不重复消费。
pub fn boost_normal_gacha(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slot_id: i64,
) -> Result<(), RuleError> {
    check_slot_state(state, slot_id, &[2, 3])?;
    let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
    if finish_at < 0 || now < 0 {
        return Err(RuleError::bad_request("招募槽位为空或招募未开始"));
    }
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
        dtnext_rules_core::mission::add_progress_branch(state, package, "BoostNormalGacha", "0", 1)?;
    }
    Ok(())
}

/// finishNormalGacha 的随机结果（WAL payload 内容）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishRecord {
    pub char_id: String,
    pub filter_tags: Vec<i64>,
    pub tags: Vec<i64>,
}

/// finishNormalGacha 的结果。
#[derive(Debug, Clone)]
pub struct FinishOutcome {
    pub char_get: CharGetOutcome,
    pub record: FinishRecord,
    /// 本次招募首次点亮、且带奖励组的累计型勋章（`/gacha/finishNormalGacha` 同响应推 medalFinish）。
    pub finished_medals: Vec<String>,
}

/// 领取招募结果：校验状态、消费冻结结果、重置槽位并发干员。
pub fn finish_normal_gacha(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    seed: u64,
    recorded: Option<&FinishRecord>,
) -> Result<FinishOutcome, RuleError> {
    check_slot_state(state, slot_id, &[2, 3])?;
    if !slot_exists(state, slot_id) {
        return Err(RuleError::bad_request(format!("招募槽位 {slot_id} 不存在")));
    }
    let start_ts = read_slot_i64(state, slot_id, "startTs").unwrap_or(-1);
    let duration = read_slot_i64(state, slot_id, "durationInSec").unwrap_or(-1);
    let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
    if start_ts < 0 || duration < 0 || finish_at < 0 {
        return Err(RuleError::bad_request("招募槽位为空或招募未开始"));
    }
    if finish_at > now {
        return Err(RuleError::bad_request(
            "招募尚未完成（请等待或用加急许可加速）",
        ));
    }
    let planned = planned_selection(state, slot_id);
    let periodic_pending = planned.as_ref().is_some_and(|saved| saved.periodic_mission_pending);
    let record = match recorded {
        Some(record) => record.clone(),
        None => {
            let data = load(package)?;
            let mut rng = Rng::new(seed);
            let (char_id, filter_tags) = match planned.map(|saved| saved.selection) {
                // 合法干员不随换包重抽；旧版误选同名陷阱的槽在聘用时按原条件补选。
                Some(selection) if selection.char_id.starts_with("char_") => {
                    (selection.char_id, selection.filter_tags)
                }
                _ => generate_valid_tags(&data, &mut rng, duration, &read_select_tags(state, slot_id))?,
            };
            let tags = refresh_tags(&data, &mut rng)?;
            FinishRecord { char_id, filter_tags, tags }
        }
    };
    write_empty_slot(state, slot_id, &record.tags)?;
    let char_get = grant_public_recruit(state, package, now, &record.char_id)?;
    if periodic_pending {
        dtnext_rules_core::mission::on_periodic_recruit_finished(state, package)?;
    }
    dtnext_rules_core::mission::on_act3d0_recruit_finished(state, package, now)?;
    dtnext_rules_core::mission::on_collection_recruit_finished(state, package, now)?;
    crate::medal_progress::record_recruit(state);
    // 本次达标的 RecruitCount 勋章随领取响应推送。
    let finished_medals =
        crate::medal_progress::settle_event_counter_medals(state, package, now, "RecruitCount")?;
    Ok(FinishOutcome {
        char_get,
        record,
        finished_medals,
    })
}

/// refreshTags 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshOutcome {
    pub tags: Vec<i64>,
    /// Some(扣减后的剩余次数) 表示确实消耗了一次人脉；None 表示未刷新。
    pub stock: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recruit_only: Option<recruit_only::GuaranteeUse>,
}

impl RefreshOutcome {
    pub fn guaranteed_tag(&self) -> Option<i64> {
        self.recruit_only
            .as_ref()
            .map(recruit_only::GuaranteeUse::tag_id)
    }
}

/// 刷新招募标签前按实际进驻推进，结算时只花费已有的人脉库存。
pub fn refresh_normal_tags_at(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    now: i64,
    seed: u64,
    recorded: Option<&RefreshOutcome>,
) -> Result<RefreshOutcome, RuleError> {
    check_slot_state(state, slot_id, &[1])?;
    let clock = crate::accrue::building_clock(state);
    let elapsed_at = now.max(clock.unwrap_or(now));
    if clock.is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), elapsed_at)?;
    }
    let outcome = refresh_normal_tags_impl(state, package, slot_id, now, seed, recorded)?;
    if clock.is_some() && outcome.stock.is_some() && crate::accrue::hire_idle_mood_enabled(state) {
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
    recorded: Option<&RefreshOutcome>,
) -> Result<RefreshOutcome, RuleError> {
    let unchanged = |state: &mut PlayerState| RefreshOutcome {
        tags: read_slot_tags(state, slot_id),
        stock: None,
        recruit_only: None,
    };
    let Some(mut rooms) = state.object_keys(&["building", "rooms", "HIRE"]) else {
        return Ok(unchanged(state));
    };
    rooms.sort();
    let mut staffed_room = None;
    let mut completed_room = None;
    for room in rooms {
        let Some(slot) = state.get(&["building", "roomSlots", room.as_str()]) else {
            continue;
        };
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
    let Some(room) = staffed_room.or(completed_room) else {
        return Ok(unchanged(state));
    };
    let stock_path = ["building", "rooms", "HIRE", room.as_str(), "refreshCount"];
    let outcome = match recorded {
        Some(recorded) => recorded.clone(),
        None => {
            let current = state.get_i64(&stock_path).unwrap_or(0);
            if current <= 0 {
                return Ok(unchanged(state));
            }
            let data = load(package)?;
            let mut rng = Rng::new(seed);
            let mut tags = refresh_tags(&data, &mut rng)?;
            let recruit_only =
                recruit_only::guarantee(state, package, now, &data, &mut rng, &mut tags);
            RefreshOutcome {
                tags,
                stock: Some(current - 1),
                recruit_only,
            }
        }
    };
    let Some(next_stock) = outcome.stock else {
        return Ok(unchanged(state));
    };
    state.set_i64(&stock_path, next_stock)?;
    write_slot_value(state, slot_id, "tags", json!(outcome.tags))?;
    if let Some(used) = &outcome.recruit_only {
        used.apply(state)?;
    }
    Ok(outcome)
}

/// 标签 id → 名称（响应/调试用）。
pub fn tag_names(package: &Package, tags: &[i64]) -> Vec<String> {
    let Ok(data) = load(package) else {
        return vec![String::new(); tags.len()];
    };
    tags.iter()
        .map(|tag| data.tag_name.get(tag).cloned().unwrap_or_default())
        .collect()
}
