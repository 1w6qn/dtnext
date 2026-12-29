use crate::prelude::*;
use crate::str_list;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub mod activity_consumption;
mod counters;
pub mod push {
    use crate::ext;
    use crate::prelude::*;

    pub const PENDING: &[&str] = &["systemPush", "pending"];

    pub fn enqueue(state: &mut PlayerState, path: &str, payload: Value) -> RuleResult {
        enqueue_messages(state, vec![message(path, payload)])
    }

    pub fn enqueue_messages(state: &mut PlayerState, messages: Vec<Value>) -> RuleResult {
        if messages.is_empty() {
            return Ok(());
        }
        let mut queue = ext::ext_read::<Vec<Value>>(state, PENDING)?.unwrap_or_default();
        queue.extend(messages);
        ext::ext_set(state, PENDING, Value::Array(queue))?;
        Ok(())
    }

    pub fn medal_finish(medals: &[String]) -> Vec<Value> {
        medals.iter().map(|id| message("medalFinish", json!({"idList":[id]}))).collect()
    }

    pub fn enqueue_medals(state: &mut PlayerState, medals: Vec<String>) -> RuleResult {
        enqueue_messages(state, medal_finish(&medals))
    }

    pub fn message(path: &str, payload: Value) -> Value {
        json!({"path":path,"payload":payload})
    }
}
mod definitions;
use counters::baseline_keys;
pub use counters::{
    MedalCounter, bump_counter, counter_definition, counter_value, freeze_baselines,
    record_manufacture, record_recycle, record_workshop_group, workshop_group_progress,
};
pub use definitions::{
    medal_defs, story_ids, MedalDef, MedalDefs, MedalGoal, MedalGroups, RosterRule, SavedMedal, StageList,
};

pub use crate::tables::{MEDAL_CONTAINER, MEDAL_TABLE};
pub const FOOTBALL_TEMPLATE: &str = "Act1FootballScores";
use crate::tables::TOWER_TABLE;
const TOWER_CONTAINER: &str = "Towers";
pub use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
const ACTIVITY_ZONE_MAP: &str = "ZoneToActivity";
use crate::stage::{STAGES_CONTAINER as STAGE_CONTAINER, STAGE_TABLE};

#[derive(Debug, Clone, Default)]
pub struct MedalRefresh {
    pub updated: usize,
    pub finished: usize,
    pub finished_ids: Vec<String>,
}

impl MedalRefresh {
    pub fn enqueue(self, state: &mut PlayerState) -> RuleResult {
        push::enqueue_medals(state, self.finished_ids)
    }
}

pub fn param_num(param: &[String], index: usize, default: i64) -> i64 {
    param
        .get(index)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .unwrap_or(default)
}

fn stage_id_prefix(stage: &str) -> Option<&str> {
    let base = stage.split('#').next()?;
    let (prefix, _) = base.rsplit_once('_')?;
    (!prefix.is_empty()).then_some(prefix)
}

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

pub fn stage_activity_id(stage_id: &str) -> Option<&str> {
    stage_id_prefix(stage_id).filter(|prefix| prefix.starts_with("act"))
}

/// 关卡所属原活动：复刻仍使用原关卡 id，优先读该 id 对应的活动，缺失时走区域映射。
pub fn stage_activity<'a>(pkg: &'a Package, stage_id: &str) -> Option<dtnext_data::Record<'a>> {
    if let Some(id) = stage_activity_id(stage_id) {
        if let Some(activity) = pkg.activity_info(id) {
            return Some(activity);
        }
    }
    let stage = pkg.record(STAGE_TABLE, STAGE_CONTAINER, stage_id)?;
    let zone = stage.str("ZoneId")?;
    let id = pkg.str(ACTIVITY_TABLE, ACTIVITY_ZONE_MAP, zone)?;
    let activity = pkg.activity_info(id)?;
    // 第十四章起主线区域也关联首发活动，章节通关章不随活动关闭。
    match activity.enum_name("Type", dtnext_data::enums::ACTIVITY_TYPE) {
        Some("YEAR_5_GENERAL" | "TYPE_MAINSS") => None,
        _ => Some(activity),
    }
}

#[derive(Clone, Copy)]
pub enum Derived {
    Progress { progress: i64, target: i64 },
    Flag(bool),
}

fn saved_value(state: &mut PlayerState, medal_id: &str, index: usize) -> Option<i64> {
    state
        .get(&["medal", "medals", medal_id, "val"])?
        .get(0)?
        .get(index)?
        .as_i64()
}

pub fn saved_target(state: &mut PlayerState, medal_id: &str) -> Option<i64> {
    saved_value(state, medal_id, 1).filter(|value| *value > 0)
}

pub fn saved_progress(state: &mut PlayerState, medal_id: &str) -> i64 {
    saved_value(state, medal_id, 0).unwrap_or(0).max(0)
}

pub fn entry_done(state: &mut PlayerState, medal_id: &str) -> bool {
    state.get_i64_or_zero(&["medal", "medals", medal_id, "fts"]) > 0
}

pub fn ensure_medal_entry(state: &mut PlayerState, medal_id: &str) -> RuleResult {
    if state.contains(&["medal", "medals", medal_id]) {
        return Ok(());
    }
    state.set_value(
        &["medal", "medals", medal_id],
        json!({ "id": medal_id, "val": [], "fts": -1, "rts": -1 }),
    )?;
    Ok(())
}

pub fn write_medal_progress(
    state: &mut PlayerState,
    now: i64,
    id: &str,
    value: Option<(i64, i64)>,
    completed: bool,
    finished: &mut Vec<String>,
) -> RuleResult {
    ensure_medal_entry(state, id)?;
    if let Some((progress, target)) = value {
        state.set_value(&["medal", "medals", id, "val"], json!([[progress, target]]))?;
    }
    if completed {
        state.set_i64(&["medal", "medals", id, "fts"], now)?;
        finished.push(id.to_owned());
    }
    Ok(())
}

/// 集齐章沿用最后一枚前置章的完成时间，只跟随本次新完成的前置章。
pub fn settle_collection_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    finished_ids: &[String],
) -> RuleResult<Vec<String>> {
    let defs = medal_defs(pkg, now);
    let seeds = finished_ids.iter().cloned().collect();
    settle_collection_defs(state, &defs, now, seeds)
}

pub fn settle_collection_defs(
    state: &mut PlayerState,
    defs: &[MedalDef],
    now: i64,
    mut newly_finished: HashSet<String>,
) -> RuleResult<Vec<String>> {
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
            if !def.available_at(finished_ts) {
                continue;
            }
            write_medal_progress(state, finished_ts, &def.id, None, true, &mut finished)?;
            newly_finished.insert(def.id.clone());
            lit_any = true;
        }
        if !lit_any {
            return Ok(finished);
        }
    }
}

impl MedalDef {
    fn resets_progress_per_edition(&self) -> bool {
        matches!(self.template.as_str(),
            "ActivityCoinCost" | "MissionCompleteSome" | "Act29SideInvestigateDailyNPC"
            | crate::activity::act46side::MEDAL_TEMPLATE | crate::activity::act42side::MEDAL_TEMPLATE
        )
    }

    pub fn reported_progress(&self, progress: i64, target: i64) -> i64 {
        // 不义之财的同档在复刻时由 265/300 变为 180/180。消费和击杀类则保留超额。
        if self.template == "TotalSimpleTokenCount" { progress.min(target) } else { progress }
    }
}

pub fn apply_derived(
    state: &mut PlayerState,
    now: i64,
    def: &MedalDef,
    entry: Option<SavedMedal>,
    derived: Derived,
    out: &mut MedalRefresh,
) -> RuleResult {
    let medal_id = &def.id;
    let current = match entry {
        Some(SavedMedal::Missing) => None,
        _ => state.object_row(&["medal", "medals", medal_id.as_str()]),
    };
    // 官服勋章达成后冻结进度，包括 66/30 等超额值。
    if current
        .as_ref()
        .and_then(|row| row.get_i64("fts"))
        .is_some_and(|fts| fts > 0)
    {
        return Ok(());
    }
    let (value, completed) = match derived {
        Derived::Flag(false) if entry != Some(SavedMedal::Missing) => return Ok(()),
        Derived::Flag(done) => (None, done),
        Derived::Progress { progress, target } => {
            let val = current.as_ref().and_then(|row| row.get_value("val"));
            let existing_target = val.as_ref().and_then(|v| v[0][1].as_i64());
            let legacy_best = existing_target.is_some_and(|old| old > 1)
                && matches!(def.template.as_str(), "Rlv2EndingWithModeGrade" | "ActMultiV3CompleteSimpleEvent");
            if target <= 0 {
                return Ok(());
            }
            let current_progress = val.as_ref().and_then(|v| v[0][0].as_i64());
            let progress = if legacy_best || def.resets_progress_per_edition() {
                progress.max(0)
            } else {
                progress.max(0).max(current_progress.unwrap_or(0))
            };
            let progress = def.reported_progress(progress, target);
            let changed = current_progress != Some(progress) || existing_target != Some(target);
            (changed.then_some((progress, target)), progress >= target)
        }
    };
    write_medal_progress(state, now, medal_id, value, completed, &mut out.finished_ids)?;
    out.updated += usize::from(value.is_some() || entry == Some(SavedMedal::Missing)) + usize::from(completed);
    Ok(())
}

pub fn finish_refresh(
    state: &mut PlayerState,
    defs: &[MedalDef],
    now: i64,
    mut out: MedalRefresh,
) -> RuleResult<MedalRefresh> {
    let seeds = out.finished_ids.iter().cloned().collect();
    let collections = settle_collection_defs(state, defs, now, seeds)?;
    out.updated += collections.len();
    out.finished_ids.extend(collections);
    out.finished = out.finished_ids.len();
    Ok(out)
}

pub fn settle_manufacture_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult {
    let defs = medal_defs(package, now);
    let consumption = activity_consumption::Targets::for_package(package);
    let mut matching = defs
        .iter()
        .filter(|def| {
            def.template == "BuildingManufactureProductTimes" && def.counter.is_some() && def.available_at(now)
        })
        .peekable();
    if matching.peek().is_none() {
        return Ok(());
    }
    let baselines = freeze_baselines(state, &defs, &consumption)?;
    let mut out = MedalRefresh::default();
    for def in matching {
        if let Some(derived) = def.counter_progress(&baselines, state) {
            apply_derived(state, now, def, None, derived, &mut out)?;
        }
    }
    finish_refresh(state, &defs, now, out)?.enqueue(state)
}
