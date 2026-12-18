//! 非 Side Story 的编号活动、主题曲纪念活动和周年线索。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;
use dtnext_rules_core::mission::BattleMissionCtx;
use dtnext_rules_core::report::{decrypt_battle_data, report_fields};

pub(crate) trait BattleMissions {
    fn advance_event_missions(
        &mut self,
        pkg: &Package,
        now: i64,
        ctx: &BattleMissionCtx,
    ) -> Result<(), RuleError>;
}

pub mod act11d0;
pub mod act12d6;
pub mod act13d5;
pub mod act3d0;
pub mod act42d0;
pub mod act5d0;
pub mod act9d0;
pub mod act_dp;
pub mod mainline_clue;
pub mod mainss;

fn matching_report(data: &str, login_time: i64, battle_id: &str, stage_id: &str) -> Option<Value> {
    let report = decrypt_battle_data(data, login_time).ok()?;
    let (id, rank, _) = report_fields(&report);
    (id == battle_id
        && (1..=3).contains(&rank)
        && report
            .get("stageId")
            .and_then(Value::as_str)
            .is_none_or(|id| id == stage_id))
    .then_some(report)
}

fn advance_battle_missions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    rank: i64,
    kills: i64,
    has_assist: bool,
) -> Result<(), RuleError> {
    state.advance_event_missions(
        package,
        now,
        &BattleMissionCtx {
            stage_id: stage_id.to_owned(),
            complete_state: rank,
            kills,
            assist_friend: has_assist,
            complete_times: 1,
            ..Default::default()
        },
    )
}
