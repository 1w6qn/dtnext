//! syncData 在状态版本和游戏日未变、时钟未回退且未超时的情况下跳过重复回算。
//! 仅由时间触发的变化最多延迟 [`GATE_TTL_SECS`] 秒。

use dtnext_data::Package;
use dtnext_rules_core::medal::MedalRefresh;
use dtnext_state::{ObjectStamp, PartitionStamp, PlayerState};
use serde_json::json;
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use crate::rlv2::CheckedBlackstream;
use crate::rlv2::CheckedSarkaz;

use crate::ext::{ext_get, ext_set};
use crate::medal_progress::{refresh_sync_medals, SyncMedals};
use crate::mission;
use crate::{recal_rune, tower, RecalRuneTables, RuleError};

const GATE_PATH: &[&str] = &["sync", "refreshGate"];

const GATE_TTL_SECS: i64 = 60;

#[derive(Debug, Clone, Default)]
pub struct SyncRefresh {
    /// 勋章刷新结果（跳过时是默认值，`finished_ids` 为空）。
    pub medals: MedalRefresh,
    pub skipped: bool,
}

#[derive(Clone, Default)]
pub struct SyncCache {
    recal: Option<Arc<PeriodCheck<RecalRuneTables>>>,
    tower: Option<Arc<PeriodCheck<Package>>>,
    blackstream: Option<Arc<CheckedBlackstream>>,
    sarkaz: Option<Arc<CheckedSarkaz>>,
    medals: SyncMedals,
    missions: Option<Arc<RosterMissions>>,
    checked: Option<Arc<mission::CheckedMissions>>,
}

/// 只复用相同内容和分区已经完成的检查。时间回拨时重新走完整刷新。
struct PeriodCheck<T> {
    source: Weak<T>,
    partition: PartitionStamp,
    extension: Option<ObjectStamp>,
    valid: std::ops::Range<i64>,
}

impl<T> PeriodCheck<T> {
    fn capture(
        state: &mut PlayerState, key: &str, source: &Arc<T>, valid: std::ops::Range<i64>,
    ) -> Option<Arc<Self>> {
        Some(Arc::new(Self {
            source: Arc::downgrade(source),
            partition: state.partition_stamp(key)?,
            extension: state.object_stamp(&[crate::ext::EXT, key]),
            valid,
        }))
    }

    fn matches(&self, state: &mut PlayerState, key: &str, source: &Arc<T>, now: i64) -> bool {
        self.valid.contains(&now)
            && self.source.as_ptr() == Arc::as_ptr(source)
            && state.partition_stamp(key).is_some_and(|stamp| self.partition.matches(&stamp))
            && match (&self.extension, state.object_stamp(&[crate::ext::EXT, key])) {
                (Some(a), Some(b)) => a.matches(&b),
                (None, None) => true,
                _ => false,
            }
    }
}

struct RosterMissions {
    package: Weak<Package>,
    chars: ObjectStamp,
    equipment: Option<PartitionStamp>,
    operators: HashSet<String>,
}

impl SyncCache {
    pub fn refresh_recal_rune(
        &mut self, state: &mut PlayerState, tables: &Arc<RecalRuneTables>, now: i64,
    ) -> Result<(), RuleError> {
        if self.recal.as_ref().is_some_and(|c| c.matches(state, recal_rune::ROOT, tables, now)) {
            return Ok(());
        }
        tables.sync_progress(state, now)?;
        self.recal = PeriodCheck::capture(state, recal_rune::ROOT, tables, now..tables.next_opening(now));
        Ok(())
    }

    pub fn refresh_tower_push(
        &mut self, state: &mut PlayerState, package: &Arc<Package>, now: i64,
    ) -> Result<Vec<serde_json::Value>, RuleError> {
        if self.tower.as_ref().is_some_and(|c| c.matches(state, "tower", package, now)) {
            return Ok(Vec::new());
        }
        let before = tower::UnlockSnapshot::capture(state);
        if tower::refresh_period(state, Some(package), now)? {
            self.tower = None;
            return Ok(before.after(state));
        }
        self.tower = tower::next_idle_check(state, package, now)
            .and_then(|end| PeriodCheck::capture(state, "tower", package, now..end));
        Ok(Vec::new())
    }

    fn refresh_missions(
        &mut self, state: &mut PlayerState, pkg: &Arc<Package>, now: i64,
    ) -> Result<(), RuleError> {
        let chars = state.object_stamp(&["troop", "chars"]);
        let equipment = state.partition_stamp("equipment");
        // 仅复用持有名单和模组任务已齐全的结论。周轮转、关卡门槛和任务前置仍逐次判断。
        if let (Some(last), Some(chars)) = (&self.missions, &chars) {
            let same_equipment = match (&last.equipment, &equipment) {
                (Some(a), Some(b)) => a.matches(b),
                (None, None) => true,
                _ => false,
            };
            if same_equipment && last.chars.matches(chars) && last.package.as_ptr() == Arc::as_ptr(pkg) {
                mission::refresh_with_operators(state, pkg, now, &last.operators, &mut self.checked)?;
                return Ok(());
            }
        }
        let operators = mission::owned_special_operators(state, pkg);
        mission::refresh_with_operators(state, pkg, now, &operators, &mut self.checked)?;
        let added = crate::equipment_mission::seed_owned_missions(state, pkg)?;
        self.missions = chars.filter(|_| added == 0).map(|chars| Arc::new(RosterMissions {
            package: Arc::downgrade(pkg),
            chars,
            equipment,
            operators,
        }));
        Ok(())
    }
}

pub fn refresh_sync(
    state: &mut PlayerState,
    pkg: &Arc<Package>,
    now: i64,
    cache: &mut SyncCache,
) -> Result<SyncRefresh, RuleError> {
    crate::progression::favor::reconcile_import(state, pkg)?;
    fill_managed_default_squad_names(state)?;
    crate::char_rotation::initialize_preset(state, pkg)?;
    crate::checkin::refresh_daily(state, pkg, now)?;
    crate::open_server::refresh_daily(state, pkg, now)?;
    crate::open_server::v3::refresh_daily(state, pkg, now)?;
    crate::campaign::refresh(state, pkg, now)?;
    if gate_allows_skip(state, now) {
        return Ok(SyncRefresh {
            medals: MedalRefresh::default(),
            skipped: true,
        });
    }
    crate::rlv2::sync_blackstream(state, pkg, now, &mut cache.blackstream)?;
    crate::rlv2::sync_jiyuan(state, pkg, now)?;
    crate::rlv2::sync_sarkaz(state, pkg, now, &mut cache.sarkaz)?;
    crate::rlv2::sync_sami(state, pkg, now)?;
    cache.refresh_missions(state, pkg, now)?;
    let medals = refresh_sync_medals(state, pkg, now, &mut cache.medals)?;
    // 必须取刷新后的版本号。写入门控自身还会使版本加一。
    let version = state.version() as i64;
    ext_set(
        state,
        GATE_PATH,
        json!({ "v": version, "ts": now, "day": crate::reset::game_day_key(now) }),
    )?;
    Ok(SyncRefresh {
        medals,
        skipped: false,
    })
}

/// Fill display defaults without treating them as player rename events.
pub fn fill_managed_default_squad_names(state: &mut PlayerState) -> Result<(), RuleError> {
    if !crate::is_managed_maxed_sandbox(state) {
        return Ok(());
    }
    for (id, name) in [("0", "编队 1"), ("1", "编队 2"), ("2", "编队 3"), ("3", "编队 4")] {
        if state.get_str(&["troop", "squads", id, "squadId"]).as_deref() != Some(id) {
            continue;
        }
        let path = ["troop", "squads", id, "name"];
        let blank = match state.get(&path) {
            None => true,
            Some(serde_json::Value::String(existing)) => existing.trim().is_empty(),
            _ => false,
        };
        if blank {
            state.set_value(&path, serde_json::Value::from(name))?;
        }
    }
    Ok(())
}

fn gate_allows_skip(state: &mut PlayerState, now: i64) -> bool {
    let Some(gate) = ext_get(state, GATE_PATH) else {
        return false;
    };
    let stored_version = gate
        .get("v")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(-1);
    let ts = gate
        .get("ts")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    let day = gate
        .get("day")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(i64::MIN);
    state.version() as i64 == stored_version.saturating_add(1)
        && day == crate::reset::game_day_key(now)
        && now >= ts
        && now - ts <= GATE_TTL_SECS
}
