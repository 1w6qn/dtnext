mod battle;
mod catalog;
mod challenges;
mod maps;
mod progress;
mod rewards;
mod runes;
mod season;
mod supplies;

use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};

use super::{ensure_obj_child, json_i64, json_str, unlocked, CrisisTables, ONE_DAY_SECONDS};
pub(super) use battle::pending_current;
pub use battle::{
    v1_battle_finish_live, v1_battle_start_live, CrisisBattleStart, CrisisV1Finish, V1BattleRequest,
};
pub(super) use catalog::Rules;
pub use challenges::{v1_claim_live, V1Claim};
pub use maps::v1_unlock_map_rank_live;
pub use runes::v1_unlock_rune_live;
use season::Season;
pub use supplies::{v1_get_all_items_live, V1Items};

const MAX_CLIENT: i64 = i32::MAX as i64;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum StageKind {
    Temporary = 0,
    Permanent = 1,
    Training = 2,
}

impl TryFrom<i64> for StageKind {
    type Error = RuleError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Temporary),
            1 => Ok(Self::Permanent),
            2 => Ok(Self::Training),
            _ => Err(RuleError::bad_request("危机合约 V1 关卡类型非法")),
        }
    }
}

pub(super) fn check_entry(state: &mut PlayerState) -> RuleResult {
    RuleError::reject_if(!unlocked(state), "危机合约 V1 需要先通关主线 2-10")?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct CrisisV1Info {
    pub ts: i64,
    pub data: Value,
    pub changed: bool,
}

pub fn v1_get_info(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
) -> RuleResult<CrisisV1Info> {
    let season = Season::enter(state, tables, now)?;
    let mut root = season.refresh(state, package.is_some());
    root["lst"] = json!(now);
    supplies::queue_season_boxes(package, tables, &mut root, now)?;
    let changed = progress::store(state, &root)?;
    Ok(CrisisV1Info {
        ts: now,
        data: season.client_data(),
        changed,
    })
}

fn settle_medals(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    season_id: &str,
) -> RuleResult {
    if let Some(package) = package {
        crate::medal_progress::settle_crisis_v1_medals(state, package, now, season_id)?;
    }
    Ok(())
}
