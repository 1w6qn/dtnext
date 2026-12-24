use crate::prelude::*;
use crate::str_list;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub mod act38side;
pub mod act44side;
pub mod act46side;
pub mod edition_params;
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

    pub fn enqueue_medals(state: &mut PlayerState, medals: Vec<String>) -> RuleResult {
        if medals.is_empty() {
            return Ok(());
        }
        enqueue(state, "medalFinish", json!({"idList":medals}))
    }

    pub fn message(path: &str, payload: Value) -> Value {
        json!({"path":path,"payload":payload})
    }
}
mod definitions;
use counters::baseline_keys;
pub use counters::{
    bump_counter, counter_key, counter_progress, counter_value, freeze_baselines,
    record_manufacture, record_recycle, record_workshop_group, workshop_group_progress,
};
pub use definitions::{
    medal_defs, story_ids, MedalActivity, MedalDef, MedalDefs, SavedMedal, StageList,
};

pub use crate::tables::{MEDAL_CONTAINER, MEDAL_TABLE};
pub const FOOTBALL_TEMPLATE: &str = "Act1FootballScores";
use crate::tables::{ACTIVITY_CLASS, TOWER_TABLE};
const TOWER_CONTAINER: &str = "Towers";
pub use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
const ACTIVITY_ZONE_MAP: &str = "ZoneToActivity";
use crate::stage::{STAGES_CONTAINER as STAGE_CONTAINER, STAGE_TABLE};
const PENDING_FINISHED_PATH: &[&str] = &["medal", "pendingFinished"];

#[derive(Debug, Clone, Default)]
pub struct MedalRefresh {
    pub updated: usize,
    pub finished: usize,
    /// 仅为带 MedalRewardGroup 的新勋章推送 medalFinish，官服完整推送范围尚未确认。
    pub finished_ids: Vec<String>,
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

/// 事件直接写入 `fts` 后，下一次刷新无法识别首次达成，需保留事件供集齐章结算。
pub fn mark_pending_finished(state: &mut PlayerState, medal_ids: &[String]) -> RuleResult {
    if medal_ids.is_empty() {
        return Ok(());
    }
    let mut current =
        crate::ext::ext_read::<BTreeSet<String>>(state, PENDING_FINISHED_PATH)?.unwrap_or_default();
    let before = current.len();
    current.extend(medal_ids.iter().cloned());
    if current.len() != before {
        crate::ext::ext_write(state, PENDING_FINISHED_PATH, &current)?;
    }
    Ok(())
}

pub fn pending_finished(state: &mut PlayerState) -> RuleResult<HashSet<String>> {
    Ok(crate::ext::ext_read(state, PENDING_FINISHED_PATH)?.unwrap_or_default())
}

pub fn stage_activity_id(stage_id: &str) -> Option<&str> {
    stage_id_prefix(stage_id).filter(|prefix| prefix.starts_with("act"))
}

struct ZoneActivities(HashMap<String, Option<String>>);

impl ZoneActivities {
    fn load(pkg: &Package) -> Self {
        let mut zones = HashMap::new();
        if let Some(list) = pkg
            .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
            .and_then(|root| root.list(ACTIVITY_ZONE_MAP))
        {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let Some(zone) = entry.str("Key") else {
                    continue;
                };
                // 与顺序查找一致，首条映射即使缺少 Value 也不能回退到后续重复键。
                zones
                    .entry(zone.to_owned())
                    .or_insert_with(|| entry.str("Value").map(str::to_owned));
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
    pkg.record(
        ACTIVITY_TABLE,
        ACTIVITY_BASIC_INFO,
        zones.0.get(zone)?.as_deref()?,
    )
}

pub fn activity_template_shop<'a>(pkg: &'a Package, activity_id: &str) -> Option<&'a str> {
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)?
        .nonempty_str("TemplateShopId")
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

/// 目标沿用存档冻结值，缺失或非正数时由调用方根据模板推导。
pub fn saved_target(state: &mut PlayerState, medal_id: &str) -> Option<i64> {
    saved_value(state, medal_id, 1).filter(|value| *value > 0)
}

pub fn saved_progress(state: &mut PlayerState, medal_id: &str) -> i64 {
    saved_value(state, medal_id, 0).unwrap_or(0).max(0)
}

pub fn entry_done(state: &mut PlayerState, medal_id: &str) -> bool {
    let entry = some_or!(
        state.object_row(&["medal", "medals", medal_id]),
        return false
    );
    if entry.get_i64("fts").is_some_and(|ts| ts > 0) {
        return true;
    }
    let Some(val) = entry.get_value("val") else {
        return false;
    };
    match (val[0][0].as_i64(), val[0][1].as_i64()) {
        (Some(progress), Some(target)) => target > 0 && progress >= target,
        _ => false,
    }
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

fn note_finished(out: &mut MedalRefresh, def: &MedalDef) {
    if def.has_reward_group {
        out.finished_ids.push(def.id.clone());
    }
}

/// 延迟结算的集齐章沿用最后一枚前置章的完成时间。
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

impl MedalDef {
    fn uses_saved_target(&self) -> bool {
        use MedalActivity::*;
        self.template != "ActivityCoinCost"
            && matches!(self.activity, Casimir | AutochessObjectives | Other)
            && !matches!(
                self.id.as_str(),
                "medal_activity_13d5_02"
                    | "medal_activity_13d5_10"
                    | "medal_activity_13side_04"
                    | "medal_activity_13side_06"
            )
            && !matches!(
                self.template.as_str(),
                crate::activity::act44side::MEDAL_TEMPLATE | FOOTBALL_TEMPLATE
            )
    }

    fn resets_progress_per_edition(&self) -> bool {
        use MedalActivity::*;
        self.template == "ActivityCoinCost"
            || matches!(
                (self.template.as_str(), self.activity),
                (
                    "MissionCompleteSome",
                    Wolumonde
                        | IdealCity
                        | Siracusano
                        | LoneTrail
                        | Volcano
                        | Tuning
                        | Firework
                        | Ruin
                        | Snow
                        | Act19side
                        | Gunsmith
                ) | (crate::activity::act46side::MEDAL_TEMPLATE, Snow)
                    | (crate::activity::act42side::MEDAL_TEMPLATE, Gunsmith)
            )
    }

    fn stores_partial_progress(&self) -> bool {
        use MedalActivity::*;
        self.template == FOOTBALL_TEMPLATE
            || matches!(
                self.activity,
                Firework
                    | Wolumonde
                    | Dossoles
                    | IdealCity
                    | Siracusano
                    | LoneTrail
                    | Volcano
                    | Tuning
                    | Ruin
                    | Act19side
                    | Snow
                    | Halfidle
                    | AutochessObjectives
            )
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
    match derived {
        Derived::Flag(false) => return Ok(()),
        Derived::Flag(true) => ensure_medal_entry(state, medal_id)?,
        Derived::Progress { progress, target } => {
            let val = current.as_ref().and_then(|row| row.get_value("val"));
            let existing_target = val.as_ref().and_then(|v| v[0][1].as_i64());
            let target = existing_target
                .filter(|&value| value > 0 && def.uses_saved_target())
                .unwrap_or(target);
            if target <= 0 {
                return Ok(());
            }
            let current_progress = val.as_ref().and_then(|v| v[0][0].as_i64());
            let progress = if def.resets_progress_per_edition() {
                progress.max(0)
            } else {
                progress.max(0).max(current_progress.unwrap_or(0))
            };
            if current.is_none()
                && progress < target
                && (progress == 0 || !def.stores_partial_progress())
            {
                return Ok(());
            }
            ensure_medal_entry(state, medal_id)?;
            if current_progress != Some(progress) || existing_target != Some(target) {
                state.set_value(
                    &["medal", "medals", medal_id, "val"],
                    json!([[progress, target]]),
                )?;
                out.updated += 1;
            }
            if progress < target {
                return Ok(());
            }
        }
    }
    state.set_i64(&["medal", "medals", medal_id, "fts"], now)?;
    newly_finished.insert(medal_id.clone());
    out.updated += 1;
    out.finished += 1;
    note_finished(out, def);
    Ok(())
}

pub fn finish_refresh(
    state: &mut PlayerState,
    defs: &[MedalDef],
    now: i64,
    newly_finished: HashSet<String>,
    full: bool,
    mut out: MedalRefresh,
) -> RuleResult<MedalRefresh> {
    // 官服 stage_complete_02 样本中，仅有历史前置时未补发集齐章。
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
    if full {
        crate::ext::ext_remove(state, PENDING_FINISHED_PATH)?;
    } else {
        mark_pending_finished(state, &event_finished)?;
    }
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
            def.template == "BuildingManufactureProductTimes" && def.counter_key.is_some()
        })
        .peekable();
    if matching.peek().is_none() {
        return Ok(());
    }
    let baselines = freeze_baselines(state, &defs, &consumption)?;
    let mut out = MedalRefresh::default();
    let mut finished = HashSet::new();
    for def in matching {
        let target = param_num(&def.params, 0, 0);
        if let Some(derived) =
            counter_progress(&baselines, state, &def.template, &def.params, target)
        {
            apply_derived(state, now, def, None, derived, &mut finished, &mut out)?;
        }
    }
    let out = finish_refresh(state, &defs, now, finished, false, out)?;
    push::enqueue_medals(state, out.finished_ids)
}
