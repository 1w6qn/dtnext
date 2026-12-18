//! 战斗与剧情通关后的主线推荐关卡和解锁链。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dtnext_data::{Package, Record};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_state::{DungeonStageEntry, DungeonStageField, PlayerState};
use serde_json::Value;

use super::battle::{resolve_stage_at, stage_not_open_yet, DUNGEON};
use crate::act20side;
use crate::act27side::event as volcano;
use crate::act32side::{self, battle as crystal_arrow};
use crate::act3d0::battle as obsidian;
use crate::act46side::battle as snow_mountain;
use crate::activity_checkin::year5;
use crate::RuleError;

/// 按活动配置顺序逐个判断，后续关卡可见前面刚写入的记录。
pub(crate) fn unlock_activity_stages<'a>(
    state: &mut PlayerState,
    stage_ids: impl IntoIterator<Item = &'a str>,
    mut stage_open: impl FnMut(&mut PlayerState, &str) -> bool,
) -> Result<Vec<String>, RuleError> {
    let mut unlocked = Vec::new();
    for id in stage_ids {
        if state.get(&[DUNGEON, "stages", id]).is_none_or(|value| value.is_null())
            && stage_open(state, id)
        {
            state.seed_dungeon_stage(id)?;
            unlocked.push(id.to_owned());
        }
    }
    Ok(unlocked)
}

/// 关卡解锁条件完成度枚举名（StageData.UnlockCondition[].CompleteState）。
pub const UNLOCK_RANK_ENUM: &str = "enum__Torappu_PlayerBattleRank";

/// 解锁条件 → 前置关卡存档 state 下限。
///
/// 枚举 `PlayerBattleRank` = FAIL(1)/PASS(2)/COMPLETE(3)，与关卡 state 同尺度
/// （1 = 失败过、2 = 二星通关、3 = 三星通关）⇒ 下限就是枚举值本身。PRTS 佐证：1-2 的
/// 解锁条件写作「2星通关 1-1」，对应数据里前置条件 PASS(2)。参考实现 requiredStateOf
/// 把 PASS→1、COMPLETE→2 是错的（它用官服满配存档「1662/1662 零违约」反推，但满配存档
/// 的前置关卡 state 全是 3，任何 ≤3 的映射都零违约，验证不具备区分度）；FAIL/ERR_ZERO
/// 不参与判定，宁放过不误伤。
fn required_state(package: &Package, complete_state: i64) -> Option<i64> {
    match package.enum_name(UNLOCK_RANK_ENUM, complete_state) {
        Some("PASS") | Some("COMPLETE") => Some(complete_state),
        Some(_) => None,
        None => (complete_state > 0).then_some(complete_state),
    }
}

/// 剧情结算与战斗开局共用前置条件，避免剧情入口绕过同一条解锁链。
pub(crate) fn stage_conditions_satisfied(
    state: &mut PlayerState,
    conditions: &[(String, i64)],
) -> bool {
    conditions.iter().all(|(stage_id, need)| {
        *need <= 0
            || state
                .get_i64(&[DUNGEON, "stages", stage_id, "state"])
                .unwrap_or(0)
                >= *need
    })
}

pub(super) fn prerequisites<'a>(
    package: &'a Package,
    record: &Record<'a>,
) -> impl Iterator<Item = (&'a str, i64)> + 'a {
    record.list("UnlockCondition").into_iter().flat_map(move |list| {
        (0..list.len()).filter_map(move |position| {
            let entry = list.table(position)?;
            let stage = entry.str("StageId").filter(|id| !id.trim().is_empty())?;
            let need = required_state(package, entry.i64("CompleteState").unwrap_or(0))?;
            Some((stage, need))
        })
    })
}

pub(super) fn on_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    rank: i64,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    advance_main_stage_progress(state, package, now, stage_id)?;
    scan_unlock_chain(state, package, stage_id, rank, now)
}

/// 解锁链静态索引（按内容包缓存；一个进程只服务一个内容包，内容包热替换时按指针重建）。
struct UnlockIndex {
    /// 关卡表顺序的关卡 id。
    ids: Vec<String>,
    /// 每关的解锁前置（空 = 无条件关卡）；已按 required_state 换算成 state 下限。
    conditions: Vec<Vec<(String, i64)>>,
    /// 前置关卡 id → 依赖它的关卡下标（表序）。
    dependents: HashMap<String, Vec<usize>>,
    /// 仅官方给定正 SlProgress 的关卡参与主线排序；零值不推测为某个普通难度节点。
    progress_by_stage: HashMap<String, i64>,
    /// 同一序号可能有多条记录，必须保留歧义而不能按字典遍历顺序选一条。
    stages_by_progress: HashMap<i64, Vec<usize>>,
}

static UNLOCK_INDEX: Mutex<Option<(usize, Arc<UnlockIndex>)>> = Mutex::new(None);

/// 取（或构建）解锁链静态索引：建一次约 18ms，之后每次结算只判定候选关卡。
fn unlock_index(package: &Package) -> Arc<UnlockIndex> {
    let key = package as *const Package as usize;
    if let Ok(guard) = UNLOCK_INDEX.lock() {
        if let Some((cached, index)) = guard.as_ref() {
            if *cached == key {
                return Arc::clone(index);
            }
        }
    }
    let index = Arc::new(build_unlock_index(package));
    if let Ok(mut guard) = UNLOCK_INDEX.lock() {
        *guard = Some((key, Arc::clone(&index)));
    }
    index
}

fn build_unlock_index(package: &Package) -> UnlockIndex {
    let mut index = UnlockIndex {
        ids: Vec::new(),
        conditions: Vec::new(),
        dependents: HashMap::new(),
        progress_by_stage: HashMap::new(),
        stages_by_progress: HashMap::new(),
    };
    let Some(keys) = package.keys(STAGE_TABLE, STAGES_CONTAINER) else {
        return index;
    };
    for key in keys {
        let mut conditions = Vec::new();
        let mut progress = 0;
        if let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, &key) {
            progress = record.i64("SlProgress").unwrap_or(0);
            conditions = prerequisites(package, &record)
                .map(|(stage, need)| (stage.trim().to_owned(), need))
                .collect();
        }
        let position = index.ids.len();
        if progress > 0 {
            index.progress_by_stage.insert(key.clone(), progress);
            index
                .stages_by_progress
                .entry(progress)
                .or_default()
                .push(position);
        }
        for (prerequisite, _) in &conditions {
            index
                .dependents
                .entry(prerequisite.clone())
                .or_default()
                .push(position);
        }
        index.ids.push(key);
        index.conditions.push(conditions);
    }
    index
}

/// 在真实通关状态写入后推进主线推荐指针；与关卡补建分开，避免「下关已存在」或
/// 「本关没有 UnlockCondition 反向边」阻断指针推进。训练/剧情也按正 SlProgress 参与。
///
/// 只采用官方连续序号 r+1 的唯一候选：缺号不跨越、重复不猜选；未知旧指针与更靠后的
/// 已有指针原样保留。候选还必须满足前置和开放窗口，零序号难度分支不映射到普通关。
fn advance_main_stage_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> Result<bool, RuleError> {
    if state
        .get_i64(&[DUNGEON, "stages", stage_id, "state"])
        .unwrap_or(0)
        < 2
    {
        return Ok(false);
    }
    if year5::chapter_stage(package, stage_id)
        && year5::active(package, now)
        && state
            .get_i64(&[DUNGEON, "stages", year5::PERMANENT_ENTRY, "state"])
            .unwrap_or(0) < 2
    {
        return Ok(false);
    }
    let index = unlock_index(package);
    let Some(&progress) = index.progress_by_stage.get(stage_id) else {
        return Ok(false);
    };
    let current = match state.get(&["status", "mainStageProgress"]) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(current)) => current,
        _ => return Ok(false),
    };
    if !current.is_empty() {
        match index.progress_by_stage.get(&current) {
            Some(&known) if known <= progress => {}
            _ => return Ok(false),
        }
    }
    let Some(next_progress) = progress.checked_add(1) else {
        return Ok(false);
    };
    let Some(candidates) = index.stages_by_progress.get(&next_progress) else {
        return Ok(false);
    };
    if candidates.len() != 1 {
        return Ok(false);
    }
    let position = candidates[0];
    let next_stage = &index.ids[position];
    let mut conditions = index.conditions[position].as_slice();
    let chapter_stage;
    if year5::chapter_stage(package, next_stage) {
        if !year5::chapter_ready(state, package, now) {
            return Ok(false);
        }
        let Some(stage) = resolve_stage_at(package, next_stage, now) else {
            return Ok(false);
        };
        chapter_stage = stage;
        conditions = &chapter_stage.unlock_conditions;
    }
    if !stage_conditions_satisfied(state, conditions)
        || stage_not_open_yet(package, next_stage, now)
        || !crate::mainss::player_stage_open(state, package, next_stage, now)
    {
        return Ok(false);
    }
    Ok(state.set_value(
        &["status", "mainStageProgress"],
        Value::String(next_stage.clone()),
    )?)
}

/// 解锁链扫描（参考实现 scanUnlockChain 的 battle 模式）：把「前置条件已满足且尚未入档」
/// 的关卡按表序写入默认状态，返回本次新解锁的关卡 id。
///
/// 与参考实现的有意差异（见 docs/design.md）：
/// - 只从**本次结算关卡的锚点**出发（参考实现还会从整份存档的已入档关卡与「全部无条件
///   关卡」出发）：后者会把 203 个尚未开放的活动玩法关卡一次性灌进存档。官方在活动开放时
///   播种这些关卡，本仓没有活动播种点，故不在这里补；
/// - 条件判定用「存档命中 OR 锚点命中」（参考实现是两项**相加**：同一条件双计会让
///   passCondition 超过条件数而永不解锁，属其遗留 bug）；
/// - `mainStageProgress` 由独立的 advance_main_stage_progress 按官方 SlProgress 推进，
///   不能把任意解锁分支或表的字典顺序当作下一主线关卡；
/// - 新条目 `noCostCnt` 恒 0：真实官服存档里「已解锁未打过」的 276 关中 271 关 noCostCnt=0
///   （其余 5 关是个别活动的特例，无成文规则），DoctoratePy/LocalArknights 的 unlockStage
///   同样写 0；参考实现 DoctorateTs 的 `noCostByMarker` 给普通关写 1 会凭空多出一次免理智。
pub(crate) fn scan_unlock_chain(
    state: &mut PlayerState,
    package: &Package,
    anchor_stage: &str,
    anchor_state: i64,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let index = unlock_index(package);
    let mut unlocked = Vec::new();
    if anchor_state >= 2 && matches!(anchor_stage, year5::LIMITED_ENTRY | year5::PERMANENT_ENTRY) {
        unlocked.extend(year5::open_chapter(state, package, now)?.map(str::to_owned));
    }
    let Some(dependents) = index.dependents.get(anchor_stage) else {
        return Ok(unlocked);
    };
    let mut writes = Vec::new();
    for &position in dependents {
        let stage_id = &index.ids[position];
        if stage_id == crate::fifth_anniv::EG6 && !crate::fifth_anniv::hidden_story_open(state) {
            continue;
        }
        let in_year5_chapter = year5::chapter_stage(package, stage_id);
        if in_year5_chapter
            && (stage_not_open_yet(package, stage_id, now) || !year5::chapter_ready(state, package, now))
        {
            continue;
        }
        if crate::vec_break::stage_belongs(package, stage_id)
            || crate::boss_rush::stage_belongs(package, stage_id)
            || crate::act_dp::stage_belongs(package, stage_id)
            || crate::football::stage_belongs(package, stage_id)
            || crate::halfidle::stage_belongs(stage_id)
            || crate::act42d0::stage_belongs(package, stage_id)
        {
            continue;
        }
        if crate::mainss::stage_open(package, stage_id, now).is_some_and(|open| {
            !open || !crate::mainss::player_stage_open(state, package, stage_id, now)
        }) {
            continue;
        }
        if !crate::act9d0::player_stage_open(state, package, stage_id, now) {
            continue;
        }
        if crate::act13d5::stage_open(package, stage_id, now).is_some_and(|open| {
            !open || !crate::act13d5::player_stage_open(state, package, stage_id, now)
        }) {
            continue;
        }
        if crate::interlock::stage_belongs(stage_id) && stage_not_open_yet(package, stage_id, now) {
            continue;
        }
        if let Some(open) = crate::story_collection::stage_gate(package, stage_id, now) {
            if !open || !crate::story_collection::entered(state) {
                continue;
            }
        }
        if crate::act36side::is_stage(stage_id)
            && (stage_not_open_yet(package, stage_id, now) || !crate::act36side::entered(state))
        {
            continue;
        }
        if crate::act45side::stage_belongs(stage_id) && stage_not_open_yet(package, stage_id, now) {
            continue;
        }
        if crate::act12side::manual_fog_stage(package, now, stage_id)
            || (crate::act11d0::stage_belongs(stage_id)
                && (stage_not_open_yet(package, stage_id, now)
                    || !crate::act11d0::player_stage_open(state, package, stage_id, now)))
        {
            continue;
        }
        if let Some(open) = crate::act5d0::stage_open(package, stage_id, now) {
            if !open || !crate::act5d0::player_stage_open(state, package, stage_id, now) {
                continue;
            }
        }
        if act20side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !act20side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act19side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act19side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act21side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act21side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act25side::content::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act25side::content::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if stage_id.starts_with("act50side_")
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act24side::stage_item_unlocked(state, package, stage_id))
        {
            continue;
        }
        if volcano::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !volcano::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act35side::stage_open(package, stage_id, now).is_some_and(|open| {
            !open || !crate::act35side::player_stage_open(state, package, stage_id, now)
        }) {
            continue;
        }
        if crate::act29side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act29side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if act32side::stage_belongs(stage_id)
            && (!crystal_arrow::stage_open(package, stage_id, now) || !act32side::unlocked(state))
        {
            continue;
        }
        if crate::act38side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act38side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act42side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act42side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act44side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act44side::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if snow_mountain::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !snow_mountain::player_stage_open(state, package, stage_id, now))
        {
            continue;
        }
        if crate::act54side::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now) || !crate::act54side::entered(state))
        {
            continue;
        }
        if crate::arkodc::stage_belongs(stage_id)
            && (!crate::arkodc::standard_stage(stage_id) || !crate::arkodc::stage_open(package, stage_id, now))
        {
            continue;
        }
        if state.get(&[DUNGEON, "stages", stage_id.as_str()]).is_some() {
            continue;
        }
        if let Some(edition) = obsidian::edition_at(package, now, stage_id) {
            if !obsidian::available(state, package, now, stage_id, edition) {
                continue;
            }
        }
        let conditions = &index.conditions[position];
        if conditions.is_empty() {
            continue;
        }
        let mut passed = true;
        for (prerequisite, need) in conditions {
            if in_year5_chapter && year5::lift_prerequisite(package, now, prerequisite) {
                continue;
            }
            let saved = state
                .get_i64(&[DUNGEON, "stages", prerequisite.as_str(), "state"])
                .unwrap_or(0);
            let anchor_hit = prerequisite == anchor_stage && anchor_state >= *need;
            if saved < *need && !anchor_hit {
                passed = false;
                break;
            }
        }
        if !passed {
            continue;
        }
        let mut entry = DungeonStageEntry::new(stage_id);
        entry.set(DungeonStageField::NoCostCount, 0);
        writes.push(entry);
        unlocked.push(stage_id.clone());
    }
    for entry in writes {
        state.put_dungeon_stage_entry(entry)?;
    }
    Ok(unlocked)
}
