use dtnext_rules_core::prelude::*;

use super::{
    abandoned, child, discard_obsolete_pending, empty_shop, ensure_obj_child, json_i64, json_str,
    unlocked, CrisisTables, ONE_DAY_SECONDS,
};
use crate::game_modes::progress;

mod battle;
mod comments;
mod graph;
mod history;
mod rewards;
mod schedule;
mod season;
mod snapshot;
mod squad;

pub(super) use battle::pending_current;
pub use battle::{v2_battle_finish, v2_battle_start_live, CrisisV2Finish, V2BattleRequest};
pub(super) use history::History;
pub use rewards::{v2_confirm_missions, CrisisEmptyOutcome};
pub use schedule::Schedule;
use season::{prepare_root, refresh_current, refresh_runes, season_progress};
pub use season::{v2_extra_rune_unlocks, v2_needs_refresh, v2_refresh, V2RuneUnlock};
pub use snapshot::{get as v2_get_snapshot, V2Snapshot};
pub(super) use squad::ProfessionMasks;

const ROOT: &str = "crisisV2";
const RUNE_LOCKED: i64 = 1;
const RUNE_UNLOCKED: i64 = 2;
const RUNE_FINISHED: i64 = 3;
pub const CRISIS_V2_STATE_READY: i64 = 1;
pub const CRISIS_V2_STATE_CLAIMED: i64 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MapKind {
    Permanent,
    Temporary,
}

impl MapKind {
    fn from_stage(stage: &Value) -> Option<Self> {
        match json_str(stage, "stageType") {
            "PERMANENT" => Some(Self::Permanent),
            "TEMPORARY" => Some(Self::Temporary),
            _ => None,
        }
    }

    fn lookup(info: &Value, map_id: &str) -> Option<Self> {
        if map_id.is_empty() {
            return None;
        }
        Self::from_stage(&info["mapStageDataMap"][map_id])
    }

    fn record<'a>(self, season: &'a Value, map_id: &str) -> &'a Value {
        match self {
            Self::Permanent => &season["permanent"],
            Self::Temporary => &season["temporary"][map_id],
        }
    }
}

fn main_map(info: &Value) -> Option<&str> {
    info["mapStageDataMap"]
        .object_entries()
        .find(|(_, stage)| MapKind::from_stage(stage) == Some(MapKind::Permanent))
        .map(|(id, _)| id.as_str())
}

pub fn v2_check_entry(state: &mut PlayerState) -> RuleResult {
    RuleError::reject_if(!unlocked(state), "危机合约 V2 需要先通关主线 2-10")?;
    Ok(())
}

pub fn v2_get_info(state: &mut PlayerState, tables: &CrisisTables, now: i64) -> RuleResult<Value> {
    v2_refresh(state, tables, now)?;
    let Some(info) = tables.v2_info() else {
        return Ok(json!({}));
    };
    let mut view = tables.v2_schedule.project(info);
    view["achievementDataMap"] = tables.v2_history.project(state);
    Ok(view)
}
