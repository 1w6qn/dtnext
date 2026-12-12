//! syncData 在状态版本和游戏日未变、时钟未回退且未超时的情况下跳过重复回算。
//! 仅由时间触发的变化最多延迟 [`GATE_TTL_SECS`] 秒。

use dtnext_data::Package;
use dtnext_state::{ObjectStamp, PartitionStamp, PlayerState};
use serde_json::json;
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use crate::rlv2::blackstream::progress::CheckedBlackstream;
use crate::rlv2::sarkaz::progress::CheckedSarkaz;

use crate::ext::{ext_get, ext_set};
use crate::medal_progress::{refresh_sync_medals, MedalRefresh, RosterMedals};
use crate::mission;
use crate::RuleError;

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
    blackstream: Option<Arc<CheckedBlackstream>>,
    sarkaz: Option<Arc<CheckedSarkaz>>,
    roster: Option<Arc<RosterMedals>>,
    missions: Option<Arc<RosterMissions>>,
    checked: Option<Arc<mission::CheckedMissions>>,
}

struct RosterMissions {
    package: Weak<Package>,
    chars: ObjectStamp,
    equipment: Option<PartitionStamp>,
    operators: HashSet<String>,
}

impl SyncCache {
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
    crate::rlv2::blackstream::progress::sync_cached(state, pkg, now, &mut cache.blackstream)?;
    crate::rlv2::jiyuan::progress::sync(state, pkg, now)?;
    crate::rlv2::sarkaz::progress::sync(state, pkg, now, &mut cache.sarkaz)?;
    crate::rlv2::sami::progress::sync(state, pkg, now)?;
    cache.refresh_missions(state, pkg, now)?;
    let medals = refresh_sync_medals(state, pkg, now, &mut cache.roster)?;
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
