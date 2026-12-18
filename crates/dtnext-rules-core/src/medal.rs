//! 勋章定义、累计基线和达成事件。制造站与全量刷新使用同一份历史进度和集齐章判定。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};
use crate::{RuleError, str_list};

pub mod act38side;
pub mod act44side;
pub mod act46side;
pub mod activity_consumption;
pub mod edition_params;
pub mod push;
mod counters;
mod definitions;
use counters::baseline_keys;
pub use counters::{
    bump_counter, counter_key, counter_progress, counter_value, freeze_baselines,
    record_manufacture, record_recycle, record_workshop_group, workshop_group_progress,
};
pub use definitions::{
    MedalActivity, MedalDef, MedalDefs, SavedMedal, StageList, medal_defs, story_ids,
};

pub use crate::tables::{MEDAL_TABLE, MEDAL_CONTAINER};
pub const FOOTBALL_TEMPLATE: &str = "Act1FootballScores";
use crate::tables::{TOWER_TABLE, ACTIVITY_CLASS};
const TOWER_CONTAINER: &str = "Towers";
/// 活动表：`activity_table.BasicInfo.<activityId>` 带 `StartTime` / `EndTime`，
/// 用于判定活动关卡章是否处在活动期间（官服活动章只在活动期按通关事件累加）。
pub use crate::tables::{ACTIVITY_TABLE, ACTIVITY_BASIC_INFO};
/// 区域 → 活动 id 映射（`activity_table.ZoneToActivity`，dict<string,string>）。
const ACTIVITY_ZONE_MAP: &str = "ZoneToActivity";
/// 关卡表（取 `Stages[stageId].ZoneId` 反查活动）。
use crate::stage::{STAGE_TABLE, STAGES_CONTAINER as STAGE_CONTAINER};
/// 事件侧点亮集合（`dnExt.medal.pendingFinished`）：battleFinish / 干员密录等直写 `fts`
/// 的路径把新达成 id 记在这里，下一轮 `refresh_medals` 并入 `newly_finished` 后清空，
/// 供集齐章（空 Template + PreMedalIdList）在「前置章达成事件」上结算。
const PENDING_FINISHED_PATH: &[&str] = &["medal", "pendingFinished"];

#[derive(Debug, Clone, Default)]
pub struct MedalRefresh {
    /// 进度被改写（或首次点 fts）的勋章数。
    pub updated: usize,
    /// 本轮新达成的勋章数。
    pub finished: usize,
    /// 本轮首次点亮、且内容包里带非空 MedalRewardGroup 的勋章 id（syncData 据此推 medalFinish）。
    ///
    /// 这是本仓沿用的保守推送范围；客户端可消费任意勋章 id 的 medalFinish，
    /// 官服完整推送时机尚未抓包确认，见 docs/research/medal-finish-push-spec.md。
    pub finished_ids: Vec<String>,
}

pub fn param_num(param: &[String], index: usize, default: i64) -> i64 {
    param
        .get(index)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .unwrap_or(default)
}

/// 关卡清单首段的所属活动 id（`act34side_01;act34side_ex01` → `act34side`）。
fn stage_spec_activity(spec: &str) -> String {
    let first = spec
        .split(';')
        .map(str::trim)
        .find(|item| !item.is_empty())
        .unwrap_or("");
    let base = first.split('#').next().unwrap_or(first);
    base.rsplit_once('_')
        .map(|(prefix, _)| prefix.to_string())
        .unwrap_or_default()
}

/// JSON 数值读数（数字/数字字符串；布尔 true 记 1；其它记 0）。
pub fn stat_number(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value as i64))
            .unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse::<i64>().unwrap_or(0),
        Some(Value::Bool(true)) => 1,
        _ => 0,
    }
}

/// 事件直接写入 `fts` 后，下一次刷新无法识别首次达成，需保留事件供集齐章结算。
pub fn mark_pending_finished(state: &mut PlayerState, medal_ids: &[String]) {
    if medal_ids.is_empty() {
        return;
    }
    let mut current: Vec<String> = match crate::ext::ext_get(state, PENDING_FINISHED_PATH) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    let mut changed = false;
    for id in medal_ids {
        if !current.iter().any(|known| known == id) {
            current.push(id.clone());
            changed = true;
        }
    }
    if changed {
        let _ = crate::ext::ext_set(state, PENDING_FINISHED_PATH, json!(current));
    }
}

/// 读事件侧点亮集合（不删除；刷新成功后再清空，失败时下一轮还能重试）。
pub fn pending_finished(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Some(Value::Array(items)) = crate::ext::ext_get(state, PENDING_FINISHED_PATH) {
        for item in items {
            if let Some(id) = item.as_str() {
                out.insert(id.to_string());
            }
        }
    }
    out
}

fn clear_pending_finished(state: &mut PlayerState) {
    let _ = crate::ext::ext_remove(state, PENDING_FINISHED_PATH);
}

/// 关卡 id 所属活动 id：去掉 `#f#`（突袭）后缀，按 `_` 前缀截断且前缀以 `act` 开头。
pub fn stage_activity_id(stage_id: &str) -> Option<&str> {
    let base = stage_id.split('#').next().unwrap_or(stage_id);
    let (prefix, _) = base.rsplit_once('_')?;
    if prefix.starts_with("act") {
        Some(prefix)
    } else {
        None
    }
}

struct ZoneActivities(HashMap<String, Option<String>>);

impl ZoneActivities {
    fn load(pkg: &Package) -> Self {
        let mut zones = HashMap::new();
        if let Some(list) = pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
            .and_then(|root| root.list(ACTIVITY_ZONE_MAP))
        {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else { continue };
                let Some(zone) = entry.str("Key") else { continue };
                // 与顺序查找一致，首条映射即使缺少 Value 也不能回退到后续重复键。
                zones.entry(zone.to_owned()).or_insert_with(|| entry.str("Value").map(str::to_owned));
            }
        }
        Self(zones)
    }
}

/// 关卡所属原活动：复刻仍使用原关卡 id，优先读该 id 对应的活动，缺失时走区域映射。
pub fn stage_activity<'a>(pkg: &'a Package, stage_id: &str) -> Option<dtnext_data::Record<'a>> {
    if let Some(id) = stage_activity_id(stage_id) {
        if let Some(activity) = pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id) {
            return Some(activity);
        }
    }
    let stage = pkg.record(STAGE_TABLE, STAGE_CONTAINER, stage_id)?;
    let zone = stage.str("ZoneId")?;
    let zones = pkg.cached_projection(|| ZoneActivities::load(pkg));
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, zones.0.get(zone)?.as_deref()?)
}

pub fn activity_template_shop<'a>(pkg: &'a Package, activity_id: &str) -> Option<&'a str> {
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)?
        .str("TemplateShopId")
        .filter(|shop| !shop.is_empty())
}

/// 单个模板的回算结果：带进度条的模板写 `val`，只有达成标记的模板（Flag）只点 `fts`。
#[derive(Clone, Copy)]
pub enum Derived {
    Progress { progress: i64, target: i64 },
    Flag(bool),
}

fn saved_value(state: &mut PlayerState, medal_id: &str, index: usize) -> Option<i64> {
    let entry = state.get(&["medal", "medals", medal_id])?;
    entry.get("val")?.get(0)?.get(index)?.as_i64()
}

/// 目标沿用存档冻结值，缺失或非正数时由调用方根据模板推导。
pub fn saved_target(state: &mut PlayerState, medal_id: &str) -> Option<i64> {
    saved_value(state, medal_id, 1).filter(|value| *value > 0)
}

pub fn saved_progress(state: &mut PlayerState, medal_id: &str) -> i64 {
    saved_value(state, medal_id, 0).unwrap_or(0).max(0)
}

pub fn entry_done(state: &mut PlayerState, medal_id: &str) -> bool {
    let Some(Value::Object(entry)) = state.get(&["medal", "medals", medal_id]) else {
        return false;
    };
    if entry.get("fts").and_then(Value::as_i64).unwrap_or(-1) > 0 {
        return true;
    }
    let Some(Value::Array(val)) = entry.get("val") else {
        return false;
    };
    let Some(Value::Array(first)) = val.first() else {
        return false;
    };
    match (
        first.first().and_then(Value::as_i64),
        first.get(1).and_then(Value::as_i64),
    ) {
        (Some(progress), Some(target)) => target > 0 && progress >= target,
        _ => false,
    }
}

/// 存档里还没有这条勋章时，按官方条目形状建一条空条目（val 空、未达成）。
pub fn ensure_medal_entry(state: &mut PlayerState, medal_id: &str) -> Result<(), RuleError> {
    if state.contains(&["medal", "medals", medal_id]) {
        return Ok(());
    }
    state.set_value(
        &["medal", "medals", medal_id],
        json!({ "id": medal_id, "val": [], "fts": -1, "rts": -1 }),
    )?;
    Ok(())
}

fn note_finished(out: &mut MedalRefresh, def: &MedalDef) {
    if def.has_reward_group {
        out.finished_ids.push(def.id.clone());
    }
}

/// 仅由新达成的前置章触发，迭代至嵌套的集齐章全部结算。
/// 延迟处理仍沿用最后一枚前置章的完成时间。
pub fn settle_collection_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    finished_ids: &[String],
) -> Result<Vec<String>, RuleError> {
    let defs = medal_defs(pkg, now);
    let seeds = finished_ids.iter().cloned().collect();
    settle_collection_defs(state, &defs, now, seeds)
}

pub fn settle_collection_defs(
    state: &mut PlayerState,
    defs: &[MedalDef],
    now: i64,
    mut newly_finished: HashSet<String>,
) -> Result<Vec<String>, RuleError> {
    let mut finished = Vec::new();
    if newly_finished.is_empty() {
        return Ok(finished);
    }
    loop {
        let mut lit_any = false;
        for def in defs.iter().filter(|def| def.template.is_empty()) {
            if def.pre.is_empty()
                || entry_done(state, &def.id)
                || !def.pre.iter().any(|id| newly_finished.contains(id))
                || !def.pre.iter().all(|id| entry_done(state, id))
            {
                continue;
            }
            let finished_ts = def
                .pre
                .iter()
                .filter_map(|id| state.get_i64(&["medal", "medals", id, "fts"]))
                .filter(|ts| *ts > 0)
                .max()
                .unwrap_or(now);
            ensure_medal_entry(state, &def.id)?;
            state.set_i64(&["medal", "medals", &def.id, "fts"], finished_ts)?;
            newly_finished.insert(def.id.clone());
            finished.push(def.id.clone());
            lit_any = true;
        }
        if !lit_any {
            return Ok(finished);
        }
    }
}

pub fn apply_derived(
    state: &mut PlayerState,
    now: i64,
    def: &MedalDef,
    entry: Option<SavedMedal>,
    derived: Derived,
    newly_finished: &mut HashSet<String>,
    out: &mut MedalRefresh,
) -> Result<(), RuleError> {
    let medal_id = &def.id;
    let template = def.template.as_str();
    let wolumonde = def.activity == MedalActivity::Wolumonde;
    let ideal_city = def.activity == MedalActivity::IdealCity;
    let act19side = def.activity == MedalActivity::Act19side;
    let siracusano = def.activity == MedalActivity::Siracusano;
    let tuning = def.activity == MedalActivity::Tuning;
    let volcano = def.activity == MedalActivity::Volcano;
    let lone_trail = def.activity == MedalActivity::LoneTrail;
    let firework = def.activity == MedalActivity::Firework;
    let gunsmith = def.activity == MedalActivity::Gunsmith;
    let ruin = def.activity == MedalActivity::Ruin;
    let snow = def.activity == MedalActivity::Snow;
    let halfidle = def.activity == MedalActivity::Halfidle;
    let autochess_objectives = def.activity == MedalActivity::AutochessObjectives;
    let dossoles = def.activity == MedalActivity::Dossoles;
    let current = match entry {
        Some(SavedMedal::Missing) => None,
        _ => state.object_row(&["medal", "medals", medal_id.as_str()]),
    };
    // 官服勋章达成后冻结进度，包括 66/30 等超额值。
    if current.as_ref().and_then(|row| row.get_i64("fts")).is_some_and(|fts| fts > 0) {
        return Ok(());
    }
    match derived {
        Derived::Flag(done) => {
            if done {
                ensure_medal_entry(state, medal_id)?;
                state.set_i64(&["medal", "medals", medal_id.as_str(), "fts"], now)?;
                newly_finished.insert(medal_id.clone());
                out.updated += 1;
                out.finished += 1;
                note_finished(out, def);
            }
        }
        Derived::Progress {
            progress,
            target: derived_target,
        } => {
            let val = current.as_ref().and_then(|row| row.get_value("val"));
            let pair = val.as_ref()
                .and_then(Value::as_array)
                .and_then(|val| val.first())
                .and_then(Value::as_array);
            let existing_target = pair.and_then(|first| first.get(1)).and_then(Value::as_i64);
            let target = match existing_target {
                Some(value)
                    if value > 0
                        && !wolumonde
                        && !dossoles
                        && !matches!(
                            medal_id.as_str(),
                            "medal_activity_13d5_02" | "medal_activity_13d5_10"
                        )
                        && !matches!(medal_id.as_str(), "medal_activity_13side_04" | "medal_activity_13side_06")
                        && !ideal_city
                        && !act19side
                        && !siracusano
                        && !lone_trail
                        && !volcano
                        && !tuning
                        && !firework
                        && !gunsmith
                        && !ruin
                        && !snow
                        && !halfidle
                        && template != crate::activity::act44side::MEDAL_TEMPLATE
                        && template != FOOTBALL_TEMPLATE => value,
                _ => derived_target,
            };
            if target <= 0 {
                return Ok(());
            }
            let current_progress = pair.and_then(|first| first.first()).and_then(Value::as_i64);
            // 独立期次的任务按本期重新计算，其余进度保留历史最高值。
            let saved_progress = current_progress.unwrap_or(0).max(0);
            let progress = if (wolumonde || ideal_city || siracusano || lone_trail || volcano || tuning || firework || ruin || snow)
                && template == "MissionCompleteSome"
                || snow && matches!(template, "ActivityCoinCost" | crate::activity::act46side::MEDAL_TEMPLATE)
                || (siracusano || lone_trail || tuning) && template == "ActivityCoinCost"
                || act19side && matches!(template, "MissionCompleteSome" | "ActivityCoinCost")
                || gunsmith && matches!(template, "MissionCompleteSome" | "ActivityCoinCost" | crate::activity::act42side::MEDAL_TEMPLATE)
            {
                progress.max(0)
            } else {
                progress.max(0).max(saved_progress)
            };
            // 首次同步不补零进度条目，仅为明确支持的模板写入未达标进度。
            if current.is_none()
                && progress < target
                && (progress == 0 || (!firework && !wolumonde && !dossoles && !ideal_city && !siracusano && !lone_trail && !volcano && !tuning && !ruin && !act19side && !snow && !halfidle
                    && !autochess_objectives
                    && template != FOOTBALL_TEMPLATE))
            {
                return Ok(());
            }
            ensure_medal_entry(state, medal_id)?;
            if current_progress != Some(progress) || existing_target != Some(target) {
                state.set_value(
                    &["medal", "medals", medal_id.as_str(), "val"],
                    json!([[progress, target]]),
                )?;
                out.updated += 1;
            }
            if progress >= target {
                state.set_i64(&["medal", "medals", medal_id.as_str(), "fts"], now)?;
                newly_finished.insert(medal_id.clone());
                out.updated += 1;
                out.finished += 1;
                note_finished(out, def);
            }
        }
    }
    Ok(())
}

pub fn finish_refresh(
    state: &mut PlayerState,
    defs: &[MedalDef],
    now: i64,
    newly_finished: HashSet<String>,
    full: bool,
    mut out: MedalRefresh,
) -> Result<MedalRefresh, RuleError> {
    // 不补发仅有历史前置的集齐章，见官服 stage_complete_02（docs/research/activity-medal-spec.md §2.3/§5）。
    let mut event_finished: Vec<String> = if !full {
        newly_finished.iter().cloned().collect()
    } else {
        Vec::new()
    };
    for id in settle_collection_defs(state, defs, now, newly_finished)? {
        if !full {
            event_finished.push(id.clone());
        }
        out.updated += 1;
        out.finished += 1;
        if let Some(def) = defs.iter().find(|def| def.id == id) {
            note_finished(&mut out, def);
        }
    }
    // 结算成功后再清除 pending，失败时保留供重试。
    if full {
        clear_pending_finished(state);
    } else if !event_finished.is_empty() {
        event_finished.sort();
        event_finished.dedup();
        mark_pending_finished(state, &event_finished);
    }
    Ok(out)
}

pub fn settle_manufacture_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let defs = medal_defs(package, now);
    let consumption = activity_consumption::Targets::for_package(package);
    let mut matching = defs.iter().filter(|def| {
        def.template == "BuildingManufactureProductTimes" && def.counter_key.is_some()
    }).peekable();
    if matching.peek().is_none() {
        return Ok(());
    }
    let baselines = freeze_baselines(state, &defs, &consumption);
    let mut out = MedalRefresh::default();
    let mut finished = HashSet::new();
    for def in matching {
        let target = param_num(&def.params, 0, 0);
        if let Some(derived) = counter_progress(&baselines, state, &def.template, &def.params, target) {
            apply_derived(state, now, def, None, derived, &mut finished, &mut out)?;
        }
    }
    let out = finish_refresh(state, &defs, now, finished, false, out)?;
    push::enqueue_medals(state, out.finished_ids)
}
