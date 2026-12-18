//! 联锁竞赛与活动解锁链、普通战斗的衔接。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::activities::shared::stages::scan_unlock_chain;
use crate::battle::{
    self, BattleStartOptions, StandardBattleFinishOutcome, StandardBattleStartOutcome,
};
use crate::multiplayer::interlock as rules;
use crate::RuleError;

pub use rules::{
    claim, needs_refresh, refresh_squad, set_defend, set_squad, stage_belongs, StageKeyDrop, Start,
    TrialDrops, ID, MAIN_ENTRY,
};

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    rules::refresh(state, package, now, |state, anchor, rank| {
        scan_unlock_chain(state, package, anchor, rank, now)?;
        Ok(())
    })
}

pub fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    request: Start<'_>,
) -> Result<StandardBattleStartOutcome, RuleError> {
    let Some(prepared) = rules::prepare_start(state, package, now, activity_id, &request)? else {
        return Ok(StandardBattleStartOutcome { result: 1, ..Default::default() });
    };
    let options = BattleStartOptions {
        use_practice_ticket: request.practice,
        is_replay: request.replay,
        ..Default::default()
    };
    let outcome = battle::start_interlock(
        state,
        package,
        now,
        prepared.stage,
        &options,
        &prepared.squad,
        request.battle_id,
    )?;
    if outcome.result == 0 {
        rules::record_start(state, &request, prepared.setup)?;
    }
    Ok(outcome)
}

pub fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    data: &str,
    stats: Option<&Value>,
    final_trial: bool,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    if data.is_empty() || !rules::can_finish(state, package, now, activity_id, final_trial) {
        return Ok(StandardBattleFinishOutcome { result: 1, ..Default::default() });
    }
    battle::battle_finish_with_stats(state, Some(package), now, data, stats)
}
