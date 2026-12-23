// 仅由时间触发的变化最多延迟 GATE_TTL_SECS 秒。

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::medal::MedalRefresh;
use dtnext_state::{ObjectStamp, PartitionStamp};
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use crate::rlv2::CheckedRogue6;
use crate::rlv2::CheckedRogue4;
use crate::ext::{ext_get, ext_set};
use crate::medal_progress::{refresh_sync_medals, SyncMedals};
use crate::mission;
use crate::{recal_rune, tower, RecalRuneTables};

const GATE_PATH: &[&str] = &["sync", "refreshGate"];

const GATE_TTL_SECS: i64 = 60;

#[derive(Debug, Clone, Default)]
pub struct SyncRefresh {
    pub medals: MedalRefresh,
    pub skipped: bool,
}

#[derive(Clone, Default)]
pub struct SyncCache {
    recal: Option<Arc<PeriodCheck<RecalRuneTables>>>,
    tower: Option<Arc<PeriodCheck<Package>>>,
    rogue_6: Option<Arc<CheckedRogue6>>,
    rogue_4: Option<Arc<CheckedRogue4>>,
    medals: SyncMedals,
    missions: Option<Arc<RosterMissions>>,
    checked: Option<Arc<mission::CheckedMissions>>,
    permanent_deepsea: Option<Arc<crate::act17side::CheckedPermanentLayout>>,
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
    pub fn refresh_deepsea(
        &mut self,
        state: &mut PlayerState,
        package: &Arc<Package>,
        now: i64,
    ) -> RuleResult {
        crate::act17side::refresh_checked(state, package, now, &mut self.permanent_deepsea)
    }

    pub fn refresh_recal_rune(
        &mut self, state: &mut PlayerState, tables: &Arc<RecalRuneTables>, now: i64,
    ) -> RuleResult {
        if self.recal.as_ref().is_some_and(|c| c.matches(state, recal_rune::ROOT, tables, now)) {
            return Ok(());
        }
        tables.sync_progress(state, now)?;
        self.recal = PeriodCheck::capture(state, recal_rune::ROOT, tables, now..tables.next_opening(now));
        Ok(())
    }

    pub fn refresh_tower_push(
        &mut self, state: &mut PlayerState, package: &Arc<Package>, now: i64,
    ) -> RuleResult<Vec<serde_json::Value>> {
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
    ) -> RuleResult {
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
) -> RuleResult<SyncRefresh> {
    crate::progression::favor::reconcile_import(state, pkg)?;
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
    crate::rlv2::sync_rogue_6(state, pkg, now, &mut cache.rogue_6)?;
    crate::rlv2::sync_rogue_5(state, pkg, now)?;
    crate::rlv2::sync_rogue_4(state, pkg, now, &mut cache.rogue_4)?;
    crate::rlv2::sync_rogue_3(state, pkg, now)?;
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

fn gate_allows_skip(state: &mut PlayerState, now: i64) -> bool {
    let gate = some_or!(ext_get(state, GATE_PATH), return false);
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
