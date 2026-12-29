use dtnext_rules_core::prelude::*;
use dtnext_rules_core::medal::MedalRefresh;
use dtnext_state::{ClientStamp, ObjectStamp, PartitionStamp};
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use crate::rlv2::CheckedRogue6;
use crate::rlv2::CheckedRogue4;

use crate::medal_progress::{refresh_sync_medals, SyncMedals};
use crate::mission;
use crate::{recal_rune, tower, RecalRuneTables};

#[derive(Debug, Clone, Default)]
pub struct SyncRefresh {
    pub medals: MedalRefresh,
    pub skipped: bool,
}

#[derive(Clone, Default)]
pub struct SyncCache {
    recal: Option<Arc<PeriodCheck<RecalRuneTables>>>,
    tower: Option<Arc<PeriodCheck<Package>>>,
    consumables: Option<Arc<PeriodCheck<Package>>>,
    rogue_6: Option<Arc<CheckedRogue6>>,
    rogue_4: Option<Arc<CheckedRogue4>>,
    medals: SyncMedals,
    missions: Option<Arc<RosterMissions>>,
    checked: Option<Arc<mission::CheckedMissions>>,
    permanent_deepsea: Option<Arc<crate::act17side::CheckedPermanentLayout>>,
    gate: Option<Arc<RefreshGate>>,
}

/// 只复用相同内容和分区已经完成的检查。时间回拨时重新走完整刷新。
struct PeriodCheck<T> {
    source: Weak<T>,
    partition: PartitionStamp,
    related_path: [&'static str; 2],
    related: Option<ObjectStamp>,
    valid: std::ops::Range<i64>,
}

impl<T> PeriodCheck<T> {
    fn capture(
        state: &mut PlayerState,
        key: &'static str,
        related_root: &'static str,
        source: &Arc<T>,
        valid: std::ops::Range<i64>,
    ) -> Option<Arc<Self>> {
        Some(Arc::new(Self {
            source: Arc::downgrade(source),
            partition: state.partition_stamp(key)?,
            related_path: [related_root, key],
            related: state.object_stamp(&[related_root, key]),
            valid,
        }))
    }

    fn matches(&self, state: &mut PlayerState, source: &Arc<T>, now: i64) -> bool {
        let [_, key] = self.related_path;
        self.valid.contains(&now)
            && self.source.as_ptr() == Arc::as_ptr(source)
            && state.partition_stamp(key).is_some_and(|stamp| self.partition.matches(&stamp))
            && match (&self.related, state.object_stamp(&self.related_path)) {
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
    pub fn expiring_items(
        &mut self, state: &mut PlayerState, package: &Arc<Package>, now: i64,
    ) -> RuleResult<Option<crate::item::ExpiredConsumables>> {
        if self.consumables.as_ref().is_some_and(|check| check.matches(state, package, now)) {
            return Ok(None);
        }
        let (due, next) = crate::item::ExpiredConsumables::scan(state, package, now)?;
        if due.is_none() {
            self.consumables = PeriodCheck::capture(state, "consumable", "reslock", package, now..next);
        }
        Ok(due)
    }

    pub fn refresh_medals(
        &mut self, state: &mut PlayerState, pkg: &Package, now: i64,
    ) -> RuleResult<MedalRefresh> {
        refresh_sync_medals(state, pkg, now, &mut self.medals)
    }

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
        if self.recal.as_ref().is_some_and(|c| c.matches(state, tables, now)) {
            return Ok(());
        }
        tables.sync_progress(state, now)?;
        self.recal = PeriodCheck::capture(
            state, recal_rune::ROOT, crate::ext::EXT, tables, now..tables.next_opening(now),
        );
        Ok(())
    }

    pub fn refresh_tower_push(
        &mut self, state: &mut PlayerState, package: &Arc<Package>, now: i64,
    ) -> RuleResult<Vec<serde_json::Value>> {
        if self.tower.as_ref().is_some_and(|c| c.matches(state, package, now)) {
            return Ok(Vec::new());
        }
        let before = tower::UnlockSnapshot::capture(state);
        if tower::refresh_period(state, Some(package), now)? {
            self.tower = None;
            return Ok(before.after(state));
        }
        self.tower = tower::next_idle_check(state, package, now)
            .and_then(|end| PeriodCheck::capture(state, "tower", crate::ext::EXT, package, now..end));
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

fn refresh_login_rewards(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    crate::checkin::refresh_daily(state, package, now)?;
    crate::open_server::refresh_daily(state, package, now)?;
    crate::open_server::v3::refresh_daily(state, package, now)
}

/// 回归判定后才推进在线时间。在线跨日时任务已先推进 lastRefreshTs，签到也须随本次增量更新。
pub fn refresh_status(state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult {
    if let Some(package) = package {
        refresh_login_rewards(state, package, now)?;
    }
    let path = &["status", "lastOnlineTs"];
    if state.get_i64(path).is_none_or(|last| last < now) {
        state.set_i64(path, now)?;
    }
    Ok(())
}

pub fn refresh_sync(
    state: &mut PlayerState,
    pkg: &Arc<Package>,
    now: i64,
    cache: &mut SyncCache,
) -> RuleResult<SyncRefresh> {
    crate::progression::favor::reconcile_import(state, pkg)?;
    crate::rlv2::expire_preset(state, pkg, now)?;
    crate::char_rotation::initialize_preset(state, pkg)?;
    refresh_login_rewards(state, pkg, now)?;
    crate::campaign::refresh(state, pkg, now)?;
    if cache
        .gate
        .as_ref()
        .is_some_and(|gate| gate.matches(state, pkg, now))
    {
        return Ok(SyncRefresh {
            medals: MedalRefresh::default(),
            skipped: true,
        });
    }
    crate::rlv2::sync_private_records(state)?;
    crate::rlv2::sync_rogue_6(state, pkg, now, &mut cache.rogue_6)?;
    crate::rlv2::sync_rogue_5(state, pkg, now)?;
    crate::rlv2::sync_rogue_4(state, pkg, now, &mut cache.rogue_4)?;
    crate::rlv2::sync_rogue_3(state, pkg, now)?;
    crate::rlv2::sync_collections(state, pkg, now)?;
    cache.refresh_missions(state, pkg, now)?;
    let medals = cache.refresh_medals(state, pkg, now)?;
    // The refresh gate is a resident-only proof, not player progress. Publishing
    // it through the staged SyncCache avoids manufacturing a hidden WAL mutation
    // when the full refresh did not change any business state.
    cache.gate = Some(Arc::new(RefreshGate::capture(state, pkg, now)));
    Ok(SyncRefresh {
        medals,
        skipped: false,
    })
}

/// 活动整分开放，勋章有自然日门槛，刷新结果只在检查当分钟内复用。
struct RefreshGate {
    package: Weak<Package>,
    client: ClientStamp,
    extension: Option<PartitionStamp>,
    version: u64,
    checked_at: i64,
}

impl RefreshGate {
    fn capture(state: &mut PlayerState, package: &Arc<Package>, now: i64) -> Self {
        Self {
            package: Arc::downgrade(package),
            client: state.client_stamp(),
            extension: state.partition_stamp(dtnext_state::EXT_PARTITION),
            version: state.version(),
            checked_at: now,
        }
    }

    fn matches(&self, state: &PlayerState, package: &Arc<Package>, now: i64) -> bool {
        self.version == state.version()
            && self.package.as_ptr() == Arc::as_ptr(package)
            && self.client.matches(state)
            && now >= self.checked_at
            && now.div_euclid(60) == self.checked_at.div_euclid(60)
            && match (
                &self.extension,
                state.partition_stamp(dtnext_state::EXT_PARTITION),
            ) {
                (Some(old), Some(current)) => old.matches(&current),
                (None, None) => true,
                _ => false,
            }
    }
}
