//! 公开招募（/gacha/normal* 7 端点）+ 可招募数据与标签生成。
//!
//! 协议对照客户端 PlayerRecruit / RecruitBuildConfigStateBean，数值读取官方内容包；
//! D:/develop/DoctorateTs/app/game/modules/gacha/recruit.ts 只提供历史实现线索。
//! - 槽位状态 recruit.normal.slots[slotId]：1 空闲 / 2 招募中 / 3 已完成（可领取）；
//! - normalGacha 开招：写 state=2、selectTags、startTs/maxFinishTs/realFinishTs/durationInSec、
//!   刷新 tags，并消耗 1 张招聘许可 7001（TKT_RECRUIT）及数据表对应费用；
//! - boostNormalGacha：仅当 state=2 时把 realFinishTs 置 now、state=3，并消耗 1 张加急许可 7002；
//! - syncNormalGacha：把已完成（realFinishTs<=now）的 state=2 槽位推到 3；
//! - finishNormalGacha：校验 started / 已完成，生成干员与划词结果，按划词结果校正 selectTags.pick，
//!   重置槽位（同 cancel）并发干员（char_grant::grant_char，from=NORMAL）；
//! - refreshTags：只有 HIRE 房间有干员进驻且剩余次数 > 0 时才扣次数并刷新 tags。
//!
//! 随机结果（刷新出的 tags、生成出的干员与划词）必须写进 WAL payload，重放时直接套用记录值，
//! 避免重放重新随机导致状态分叉。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::char_grant::{grant_char, CharGetOutcome};
use crate::item::deduct;
use crate::RuleError;

/// gacha_table 根类。
const GACHA_TABLE: &str = "gacha_table";
const GACHA_CLASS: &str = "clz_Torappu_GachaData";
const GACHA_TAGS: &str = "GachaTags";
const GACHA_RARITY_TABLE: &str = "RecruitRarityTable";
const GACHA_SPECIAL_TABLE: &str = "SpecialTagRarityTable";
const GACHA_DETAIL: &str = "RecruitDetail";
const CHARACTER_TABLE: &str = "character_table";
const CHARACTERS: &str = "Characters";
const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";
/// 招聘许可 / 加急许可的 item id。
const RECRUIT_LICENSE_ID: &str = "7001";
const INSTANT_TICKET_ID: &str = "7002";
/// 单槽刷新标签数。
const TAG_COUNT: usize = 5;
/// 客户端 RecruitBuildConfigStateBean.MIN_BUILD_TIME / MAX_TAG_SELECT_NUM。
const MIN_RECRUIT_SECONDS: i64 = 3_600;
const MAX_SELECTED_TAGS: usize = 3;

/// 可招募干员的数据（进程内只加载一次）。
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
}

static RECRUIT_DATA: OnceLock<RecruitData> = OnceLock::new();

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

/// 解析 RecruitDetail：按星级段收集「可招募干员英文名 → 星级索引」。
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

fn profession_tag(name: &str) -> Option<i64> {
    match name {
        "MEDIC" => Some(4),
        "WARRIOR" => Some(1),
        "PIONEER" => Some(8),
        "TANK" => Some(3),
        "SNIPER" => Some(2),
        "CASTER" => Some(6),
        "SUPPORT" => Some(5),
        "SPECIAL" => Some(7),
        _ => None,
    }
}

fn load(package: &Package) -> RecruitData {
    let mut tag_name = BTreeMap::new();
    let mut name2tag: BTreeMap<String, i64> = BTreeMap::new();
    let mut rarity_table = BTreeMap::new();
    let mut special_table = BTreeMap::new();
    let mut recruitable = BTreeMap::new();
    if let Some(root) = package.root_record(GACHA_TABLE, GACHA_CLASS) {
        if let Some(tags) = root.list(GACHA_TAGS) {
            for index in 0..tags.len() {
                let Some(tag) = tags.table(index) else {
                    continue;
                };
                let Some(id) = tag.i64("TagId") else {
                    continue;
                };
                // 参考实现 slice(0, -2)：去掉末尾的男性/女性干员标签（1012/1013）。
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
    }

    let mut chars = Vec::new();
    let mut by_rarity: Vec<Vec<usize>> = vec![Vec::new(); 6];
    let mut keys = package
        .keys(CHARACTER_TABLE, CHARACTERS)
        .unwrap_or_default();
    keys.sort();
    for char_id in keys {
        let Some(record) = package.record(CHARACTER_TABLE, CHARACTERS, &char_id) else {
            continue;
        };
        // 招募说明文本用的是客户端本地化名（中文），机器人/联动干员则是英文名；
        // 因此同时接受 Name 与 Appellation 两种键。
        let name = record.str("Name");
        let appellation = record.str("Appellation");
        let matched = name
            .into_iter()
            .chain(appellation)
            .any(|candidate| recruitable.contains_key(candidate));
        if !matched {
            continue;
        }
        let rarity = record.i64("Rarity").unwrap_or(0).clamp(0, 5);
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
            .and_then(|value| package.enum_name(PROFESSION_ENUM, value))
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

    RecruitData {
        tag_name,
        chars,
        by_rarity,
        rarity_table,
        special_table,
    }
}

fn data(package: &Package) -> &'static RecruitData {
    RECRUIT_DATA.get_or_init(|| load(package))
}

/// 确定性要求不高的小随机源：splitmix64。
struct Rng {
    state: u64,
}

impl Rng {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15);
        let pid = std::process::id() as u64;
        Self {
            state: nanos ^ (pid << 32) ^ 0x9E3779B97F4A7C15,
        }
    }

    fn bounded(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (crate::random::next_u64(&mut self.state) % bound as u64) as usize
    }

    /// 按权重抽一个 key（有放回）。
    fn weighted(&mut self, weights: &[(i64, f64)]) -> i64 {
        let total: f64 = weights.iter().map(|(_, weight)| *weight).sum();
        let mut point = (crate::random::next_u64(&mut self.state) as f64 / u64::MAX as f64) * total;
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
fn refresh_tags(data: &RecruitData, rng: &mut Rng) -> Vec<i64> {
    let weights: [(i64, f64); 6] = [
        (5, 0.210417),
        (4, 0.523127),
        (3, 14.988323),
        (2, 79.11354),
        (1, 3.51041),
        (0, 0.554183),
    ];
    let mut tags: BTreeSet<i64> = BTreeSet::new();
    while tags.len() < TAG_COUNT {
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
        if tags.is_empty() {
            break;
        }
    }
    let pool: Vec<i64> = tags.into_iter().collect();
    let mut picked = rng.sample(&pool, TAG_COUNT);
    picked.sort();
    picked
}

/// 计算稀有度范围：duration 分钟 -> RecruitRarityTable，540 分钟起用特殊标签覆盖。
fn rarity_range(data: &RecruitData, minutes: i64, selected: &[i64]) -> (i64, i64) {
    let range = data
        .rarity_table
        .get(&minutes)
        .copied()
        .or_else(|| data.rarity_table.get(&540).copied())
        .unwrap_or((0, 3));
    if minutes >= 540 {
        for (tag, rarities) in &data.special_table {
            if selected.contains(tag) {
                let first = *rarities.first().unwrap_or(&range.0);
                let last = *rarities.last().unwrap_or(&range.1);
                return (first, last);
            }
        }
    }
    range
}

/// 生成一次招募结果：(干员 id, 需要划掉（结果干员不具备）的玩家标签)。
fn generate_valid_tags(
    data: &RecruitData,
    rng: &mut Rng,
    duration: i64,
    tag_list: &[i64],
) -> Result<(String, Vec<i64>), RuleError> {
    if data.chars.is_empty() {
        return Err(RuleError::bad_request("内容包缺少可公开招募的干员"));
    }
    let pick_count = rng.bounded(4);
    let selected = rng.sample(tag_list, pick_count);
    let minutes = ((duration as f64) / 60.0).round() as i64;
    let (start, end) = rarity_range(data, minutes, &selected);
    let mut matched: Vec<(usize, usize)> = Vec::new();
    for rarity in start.max(0)..=end.clamp(0, 5) {
        let Some(pool) = data.by_rarity.get(rarity as usize) else {
            continue;
        };
        for index in pool {
            let hits = data.chars[*index]
                .tags
                .iter()
                .filter(|tag| selected.contains(tag))
                .count();
            if hits > 0 {
                matched.push((*index, hits));
            }
        }
    }
    matched.sort_by(|left, right| right.1.cmp(&left.1));
    let char_index = if matched.is_empty() {
        let weights = [5.0, 15.0, 77.0, 2.0, 1.0, 1.0];
        let low = start.clamp(0, 5) as usize;
        let high = end.clamp(0, 5) as usize;
        let slice: Vec<(i64, f64)> = (low..=high)
            .filter(|index| !data.by_rarity[*index].is_empty())
            .map(|index| (index as i64, weights[index]))
            .collect();
        if slice.is_empty() {
            return Err(RuleError::bad_request("内容包缺少该时长可招募的干员"));
        }
        let rarity = rng.weighted(&slice).clamp(0, 5) as usize;
        let pool = &data.by_rarity[rarity];
        pool[rng.bounded(pool.len())]
    } else {
        matched[rng.bounded(matched.len())].0
    };
    let picked = &data.chars[char_index];
    let filter = tag_list
        .iter()
        .copied()
        .filter(|tag| !picked.tags.contains(tag))
        .collect();
    Ok((picked.char_id.clone(), filter))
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

fn read_select_tags(state: &mut PlayerState, slot_id: i64) -> Vec<(i64, bool)> {
    let (key, field) = slot_field(slot_id, "selectTags");
    state
        .get(&["recruit", "normal", "slots", key.as_str(), field.as_str()])
        .and_then(|value| value.as_array().cloned())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let tag = item.get("tagId").and_then(Value::as_i64)?;
                    let pick = item.get("pick").and_then(Value::as_i64).unwrap_or(0) != 0;
                    Some((tag, pick))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 写空槽（cancel / buy 建槽 / finish 重置共用）。
fn write_empty_slot(
    state: &mut PlayerState,
    slot_id: i64,
    tags: &[i64],
) -> Result<bool, RuleError> {
    let mut changed = false;
    changed |= write_slot_i64(state, slot_id, "state", 1)?;
    changed |= write_slot_i64(state, slot_id, "startTs", -1)?;
    changed |= write_slot_i64(state, slot_id, "maxFinishTs", -1)?;
    changed |= write_slot_i64(state, slot_id, "realFinishTs", -1)?;
    changed |= write_slot_i64(state, slot_id, "durationInSec", -1)?;
    changed |= write_slot_value(state, slot_id, "selectTags", json!([]))?;
    changed |= write_slot_value(state, slot_id, "tags", json!(tags))?;
    Ok(changed)
}

fn tags_or_random(tags: Option<&[i64]>, package: &Package) -> Vec<i64> {
    match tags {
        Some(recorded) => recorded.to_vec(),
        None => {
            let mut rng = Rng::new();
            refresh_tags(data(package), &mut rng)
        }
    }
}

/// 把已到时间的招募中槽位推到「可领取」。
pub fn sync_normal_gacha(state: &mut PlayerState, now: i64) -> Result<bool, RuleError> {
    let Some(keys) = state.object_keys(&["recruit", "normal", "slots"]) else {
        return Ok(false);
    };
    let mut changed = false;
    for raw_key in keys {
        let Ok(slot_id) = raw_key.parse::<i64>() else {
            continue;
        };
        let is_running = read_slot_i64(state, slot_id, "state") == Some(2);
        let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
        if is_running && finish_at != -1 && finish_at <= now {
            changed |= write_slot_i64(state, slot_id, "state", 3)?;
        }
    }
    Ok(changed)
}

/// 取消招募 / 重置槽位（tags 为 None 时随机刷新，为重放时传入记录值）。
pub fn cancel_normal_gacha(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    tags: Option<&[i64]>,
) -> Result<Vec<i64>, RuleError> {
    check_slot_state(state, slot_id, &[2])?;
    let finish_at = read_slot_i64(state, slot_id, "realFinishTs").unwrap_or(-1);
    if finish_at != -1 && finish_at <= now {
        return Err(RuleError::bad_request("招募已经完成，无法取消"));
    }
    cancel_normal_gacha_legacy(state, package, slot_id, tags)
}

/// 旧 WAL op=111：保留历史上任意槽位重置语义，不用于实时请求。
pub fn cancel_normal_gacha_legacy(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    tags: Option<&[i64]>,
) -> Result<Vec<i64>, RuleError> {
    let tags = tags_or_random(tags, package);
    write_empty_slot(state, slot_id, &tags)?;
    Ok(tags)
}

/// 招募位上限（内容包 `gamedata_const.normalRecruitLockedString` 恰好 4 条：
/// 前两条「通关 0-2 后解锁」、后两条「人力办公室 2 / 3 级后解锁」）。
const MAX_RECRUIT_SLOTS: i64 = 4;
/// 解锁前两个招募位所需的通关关卡（0-2）。
const RECRUIT_UNLOCK_STAGE: &str = "main_00-02";
/// 解锁第 3 / 第 4 个招募位所需的办公室（HIRE）等级。
const RECRUIT_SLOT_HIRE_LEVEL: [i64; 2] = [2, 3];

/// 办公室（HIRE）当前等级：取所有 HIRE 房间槽位的最高等级（未建为 0）。
fn hire_room_level(state: &mut PlayerState) -> i64 {
    let Some(slots) = state.get(&["building", "roomSlots"]) else {
        return 0;
    };
    let Some(map) = slots.as_object() else {
        return 0;
    };
    map.values()
        .filter(|slot| slot.get("roomId").and_then(Value::as_str) == Some("HIRE"))
        .map(|slot| slot.get("level").and_then(Value::as_i64).unwrap_or(0))
        .max()
        .unwrap_or(0)
}

/// 购买招募位（把槽位置为空闲；越界或未满足解锁条件 400）。
///
/// 解锁条件来自内容包 `gamedata_const.normalRecruitLockedString`（4 条，与 4 个招募位一一对应）：
/// 前两个招募位要求通关 0-2（`dungeon.stages[main_00-02].state >= 2`），第 3 / 第 4 个分别要求
/// 人力办公室 2 / 3 级。禁止重置招募中/可领取的槽位；旧 WAL 使用 legacy 入口。
pub fn buy_recruit_slot(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    tags: Option<&[i64]>,
) -> Result<Vec<i64>, RuleError> {
    if slot_exists(state, slot_id) {
        check_slot_state(state, slot_id, &[0, 1])?;
        // 已购买的空闲槽幂等返回；不重新检查解锁条件，也不生成或套用新标签。
        if read_slot_i64(state, slot_id, "state") == Some(1) {
            return Ok(read_slot_tags(state, slot_id));
        }
    }
    check_recruit_slot_unlock(state, slot_id)?;
    buy_recruit_slot_legacy(state, package, slot_id, tags)
}

/// 旧 WAL op=112：保留已有槽位直接置为空闲的历史行为。
pub fn buy_recruit_slot_legacy(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    tags: Option<&[i64]>,
) -> Result<Vec<i64>, RuleError> {
    if tags.is_none() {
        check_recruit_slot_unlock(state, slot_id)?;
    }
    let existing = state
        .object_keys(&["recruit", "normal", "slots"])
        .map(|keys| keys.len() as i64)
        .unwrap_or(0);
    if slot_id < 0 || slot_id > existing {
        return Err(RuleError::bad_request(format!("未知招募位: {slot_id}")));
    }
    if slot_exists(state, slot_id) {
        write_slot_i64(state, slot_id, "state", 1)?;
        Ok(read_slot_tags(state, slot_id))
    } else {
        let tags = tags_or_random(tags, package);
        write_empty_slot(state, slot_id, &tags)?;
        Ok(tags)
    }
}

/// 校验招募位是否已解锁（内容包规则：0/1 通关 0-2；2/3 办公室 2/3 级）。
fn check_recruit_slot_unlock(state: &mut PlayerState, slot_id: i64) -> Result<(), RuleError> {
    if !(0..MAX_RECRUIT_SLOTS).contains(&slot_id) {
        return Err(RuleError::bad_request(format!("招募位已达上限: {slot_id}")));
    }
    if slot_id < 2 {
        let cleared = state
            .get_i64(&["dungeon", "stages", RECRUIT_UNLOCK_STAGE, "state"])
            .unwrap_or(0)
            >= 2;
        if !cleared {
            return Err(RuleError::bad_request(format!(
                "通关 0-2 后解锁招募位: {slot_id}"
            )));
        }
        return Ok(());
    }
    let need = RECRUIT_SLOT_HIRE_LEVEL[(slot_id - 2) as usize];
    let level = hire_room_level(state);
    if level < need {
        return Err(RuleError::bad_request(format!(
            "人力办公室 {need} 级后解锁招募位: {slot_id}（当前 {level} 级）"
        )));
    }
    Ok(())
}

fn check_slot_state(
    state: &mut PlayerState,
    slot_id: i64,
    allowed: &[i64],
) -> Result<(), RuleError> {
    if !(0..MAX_RECRUIT_SLOTS).contains(&slot_id) || !slot_exists(state, slot_id) {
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
    tags: Option<&[i64]>,
) -> Result<Vec<i64>, RuleError> {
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
    if gold > 0 {
        deduct(state, "GOLD", "龙门币", "4001", None, gold)?;
    }
    normal_gacha_legacy(state, package, now, slot_id, tag_list, duration, tags)
}

/// 旧 WAL op=113：只扣许可，不补扣本轮新增的数据表费用，也不追加实时请求校验。
pub fn normal_gacha_legacy(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    tag_list: &[i64],
    duration: i64,
    tags: Option<&[i64]>,
) -> Result<Vec<i64>, RuleError> {
    let tags = tags_or_random(tags, package);
    let select: Vec<Value> = tag_list
        .iter()
        .map(|tag| json!({ "tagId": tag, "pick": 1 }))
        .collect();
    write_slot_i64(state, slot_id, "state", 2)?;
    write_slot_i64(state, slot_id, "startTs", now)?;
    write_slot_i64(state, slot_id, "maxFinishTs", now.saturating_add(duration))?;
    write_slot_i64(state, slot_id, "realFinishTs", now.saturating_add(duration))?;
    write_slot_i64(state, slot_id, "durationInSec", duration)?;
    write_slot_value(state, slot_id, "selectTags", Value::Array(select))?;
    write_slot_value(state, slot_id, "tags", json!(tags))?;
    // 招募许可由专用规则扣减，不属于 /user/useItem 允许直接使用的物品。
    deduct(
        state,
        "TKT_RECRUIT",
        "招聘许可",
        RECRUIT_LICENSE_ID,
        None,
        1,
    )?;
    // 任务事件：公开招募开始（NormalGacha / BoostNormalGacha）。
    crate::mission::on_recruit_start(state, package)?;
    Ok(tags)
}

/// 加急完成招募：尚未到期时消耗 1 张加急许可，到期或已加急则不重复消费。
pub fn boost_normal_gacha(
    state: &mut PlayerState,
    package: &Package,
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
        write_slot_i64(state, slot_id, "state", 3)?;
        return Ok(());
    }
    check_slot_state(state, slot_id, &[2])?;
    check_recruit_balance(state, "instantFinishTicket", 1, "加急许可")?;
    boost_normal_gacha_legacy(state, package, now, slot_id)
}

/// 旧 WAL op=114：保留历史 state=2 时无条件扣一张许可的语义。
pub fn boost_normal_gacha_legacy(
    state: &mut PlayerState,
    _package: &Package,
    now: i64,
    slot_id: i64,
) -> Result<(), RuleError> {
    if !slot_exists(state, slot_id) || read_slot_i64(state, slot_id, "state") != Some(2) {
        return Ok(());
    }
    write_slot_i64(state, slot_id, "realFinishTs", now)?;
    write_slot_i64(state, slot_id, "state", 3)?;
    deduct(
        state,
        "TKT_INST_FIN",
        "加急许可",
        INSTANT_TICKET_ID,
        None,
        1,
    )?;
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

/// 领取招募结果：校验状态 → 生成结果 → 校正 selectTags.pick → 重置槽位 → 发干员。
pub fn finish_normal_gacha(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    recorded: Option<&FinishRecord>,
) -> Result<FinishOutcome, RuleError> {
    check_slot_state(state, slot_id, &[2, 3])?;
    finish_normal_gacha_legacy(state, package, now, slot_id, recorded)
}

/// 旧 WAL op=115：记录的干员、划词和新标签照原记录结算，不补充状态限制。
pub fn finish_normal_gacha_legacy(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    slot_id: i64,
    recorded: Option<&FinishRecord>,
) -> Result<FinishOutcome, RuleError> {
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
    let select = read_select_tags(state, slot_id);
    let tag_list: Vec<i64> = select.iter().map(|(tag, _)| *tag).collect();
    let record = match recorded {
        Some(record) => record.clone(),
        None => {
            let mut rng = Rng::new();
            let (char_id, filter_tags) =
                generate_valid_tags(data(package), &mut rng, duration, &tag_list)?;
            let tags = refresh_tags(data(package), &mut rng);
            FinishRecord {
                char_id,
                filter_tags,
                tags,
            }
        }
    };
    let updated: Vec<Value> = select
        .iter()
        .map(|(tag, _)| {
            json!({ "tagId": tag, "pick": if record.filter_tags.contains(tag) { 1 } else { 0 } })
        })
        .collect();
    write_slot_value(state, slot_id, "selectTags", Value::Array(updated))?;
    write_empty_slot(state, slot_id, &record.tags)?;
    let char_get = grant_char(state, package, now, &record.char_id, "NORMAL")?;
    // 勋章 RecruitCount：公开招募完成次数（实时/重放共用本函数）。
    crate::medal_progress::record_recruit(state);
    // 事件侧定向结算：本次招募若正好让某枚 RecruitCount 章达标，就在同一个响应里推送
    // medalFinish（Phase 1，只对有奖励组的章），重放时 fts 已 > 0 自动跳过。
    let finished_medals =
        crate::medal_progress::settle_event_counter_medals(state, package, now, "RecruitCount")?;
    Ok(FinishOutcome {
        char_get,
        record,
        finished_medals,
    })
}

/// refreshTags 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshOutcome {
    pub changed: bool,
    pub tags: Vec<i64>,
    /// Some(扣减后的剩余次数) 表示确实消耗了一次人脉；None 表示未刷新。
    pub stock: Option<i64>,
}

/// 刷新招募标签：需要 HIRE 房间有干员进驻且次数 > 0。
pub fn refresh_normal_tags(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    tags: Option<&[i64]>,
    stock: Option<Option<i64>>,
) -> Result<RefreshOutcome, RuleError> {
    check_slot_state(state, slot_id, &[1])?;
    refresh_normal_tags_impl(state, package, slot_id, tags, stock, false)
}

/// 新版刷新请求先推进办公室库存，再消费次数；旧记录继续走不带时钟的入口。
pub fn refresh_normal_tags_at(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    tags: Option<&[i64]>,
    stock: Option<Option<i64>>,
    now: i64,
) -> Result<RefreshOutcome, RuleError> {
    check_slot_state(state, slot_id, &[1])?;
    let clock = crate::accrue::building_clock(state);
    let now = now.max(clock.unwrap_or(now));
    if clock.is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    }
    let outcome = refresh_normal_tags_impl(state, package, slot_id, tags, stock, false)?;
    if clock.is_some() && outcome.stock.is_some() && crate::accrue::hire_idle_mood_enabled(state) {
        crate::recompute_char_scales_at(state, Some(package), now)?;
    } else if clock.is_some() {
        crate::accrue::refresh_hire_timeline(state, package, now)?;
    }
    Ok(outcome)
}

/// 旧 WAL op=116：保留历史未限制槽位状态、按数组长度判断进驻的语义。
pub fn refresh_normal_tags_legacy(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    tags: Option<&[i64]>,
    stock: Option<Option<i64>>,
) -> Result<RefreshOutcome, RuleError> {
    refresh_normal_tags_impl(state, package, slot_id, tags, stock, true)
}

fn refresh_normal_tags_impl(
    state: &mut PlayerState,
    package: &Package,
    slot_id: i64,
    tags: Option<&[i64]>,
    stock: Option<Option<i64>>,
    legacy: bool,
) -> Result<RefreshOutcome, RuleError> {
    if !slot_exists(state, slot_id) {
        return Ok(RefreshOutcome {
            changed: false,
            tags: read_slot_tags(state, slot_id),
            stock: None,
        });
    }
    let Some(rooms) = state.object_keys(&["building", "rooms", "HIRE"]) else {
        return Ok(RefreshOutcome {
            changed: false,
            tags: read_slot_tags(state, slot_id),
            stock: None,
        });
    };
    let mut hire_room: Option<String> = None;
    for room in rooms {
        let occupants = state
            .get(&["building", "roomSlots", room.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .map(|items| {
                if legacy {
                    items.len()
                } else {
                    items
                        .iter()
                        .filter(|item| item.as_i64().is_some_and(|id| id > 0))
                        .count()
                }
            })
            .unwrap_or(0);
        if occupants > 0 {
            hire_room = Some(room);
            break;
        }
    }
    let Some(room) = hire_room else {
        return Ok(RefreshOutcome {
            changed: false,
            tags: read_slot_tags(state, slot_id),
            stock: None,
        });
    };
    // 重放时直接套用记录值（Some(None) = 未消耗），执行时读房间剩余次数。
    let next_stock = match stock {
        Some(recorded) => recorded,
        None => {
            let current = state
                .get_i64(&["building", "rooms", "HIRE", room.as_str(), "refreshCount"])
                .or_else(|| {
                    // 旧存档的刷新次数兼容字段（已迁进 dnExt）。
                    crate::ext::ext_get_i64(state, &["building", "hireRefresh", room.as_str()])
                })
                .unwrap_or(0);
            if current <= 0 {
                None
            } else {
                Some(current - 1)
            }
        }
    };
    let Some(next_stock) = next_stock else {
        return Ok(RefreshOutcome {
            changed: false,
            tags: read_slot_tags(state, slot_id),
            stock: None,
        });
    };
    state.set_i64(
        &["building", "rooms", "HIRE", room.as_str(), "refreshCount"],
        next_stock,
    )?;

    let tags = tags_or_random(tags, package);
    write_slot_value(state, slot_id, "tags", json!(tags))?;
    Ok(RefreshOutcome {
        changed: true,
        tags,
        stock: Some(next_stock),
    })
}

/// 标签 id → 名称（响应/调试用）。
pub fn tag_names(package: &Package, tags: &[i64]) -> Vec<String> {
    let data = data(package);
    tags.iter()
        .map(|tag| data.tag_name.get(tag).cloned().unwrap_or_default())
        .collect()
}
