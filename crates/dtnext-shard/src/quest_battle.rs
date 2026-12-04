//! 普通关卡与活动共用的战斗提交。

use super::*;
use dtnext_rules::battle::continuous;
use dtnext_rules::StandardBattleFinishOutcome;
use serde_json::Value;
use std::ops::ControlFlow;

mod activity;
mod receipt;
mod reply;
mod start;

use activity::BattleActivities;

struct FinishEntry<'a> {
    act24_id: Option<&'a str>,
    lone_trail: bool,
    continuing: bool,
}

impl ShardWorker {
    /// 单场与连续代理共用战斗结算，续战在同一次提交里开启下一场。
    pub(super) fn quest_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
        act24_id: Option<&str>,
        battle_data: Option<&serde_json::Value>,
        lone_trail_entry: bool,
        continuing: bool,
    ) -> ShardResult {
        let entry = FinishEntry {
            act24_id,
            lone_trail: lone_trail_entry,
            continuing,
        };
        let Some(data) = data.map(str::trim).filter(|data| !data.is_empty()) else {
            return self.reject_quest_finish(uid, &entry);
        };
        let receipt_key = entry.receipt_key(data);
        let round = match self.quest_finish_submission(uid, &entry, data, receipt_key.as_deref())? {
            ControlFlow::Continue(round) => round,
            ControlFlow::Break(reply) => return Ok(reply),
        };
        let was_continuous = round.is_some();
        let next_battle_id = continuing.then(|| training_battle_id(now, uid));
        let resources = self.resources.clone();
        let package = resources.package.as_deref();
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let pending = dtnext_rules::ext::ext_get(&mut prepared, &["battle", "pendingBattle"]);
        let was_multiple = pending
            .as_ref()
            .is_some_and(|row| row.get("multipleTimes").is_some());
        let mut outcome = dtnext_rules::battle::battle_finish_with_patterns(
            &mut prepared,
            package,
            now,
            data,
            battle_data,
            resources.stage_drop_patterns.as_ref(),
        )?;
        let activities = BattleActivities::settle(
            &mut prepared,
            &resources,
            uid,
            now,
            pending.as_ref(),
            &mut outcome,
            self.store.is_some(),
        )?;
        social::record_battle_assist(&mut prepared, package, uid, now, pending.as_ref(), &outcome)?;
        let continued = match (round, package) {
            (Some(round), Some(package)) if outcome.applied => {
                let receipt = continuous::advance(
                    round,
                    &mut prepared,
                    package,
                    now,
                    &mut outcome,
                    next_battle_id.as_deref().unwrap_or(""),
                )?;
                continuous::remember_delta(&mut prepared)?;
                Some(receipt)
            }
            _ => None,
        };
        let activity_notices =
            activity::take_notices(&mut prepared, outcome.applied && !continuing)?;
        if let Some(key) = receipt_key.filter(|_| outcome.applied && !was_continuous) {
            entry.remember_receipt(&mut prepared, &outcome, &key)?;
        }
        if let Some(counter) = activities.checkin_counter {
            self.commit_checkin_counter(
                uid,
                &mut prepared,
                dtnext_rules::activity_checkin::all_player::ACTIVITY_ID,
                counter,
                1,
            )?;
        } else if outcome.applied {
            let operation = activities.operation(
                package,
                now,
                &outcome,
                was_continuous || was_multiple,
                act24_id.is_some(),
                self.store.is_some(),
            );
            self.append_activity_battle(uid, now, operation, &mut prepared)?;
        }
        if activities.checkin_counter.is_some() || outcome.applied {
            self.players
                .get_mut(uid)
                .expect("prepared battle player")
                .publish_state(prepared);
        }
        self.refresh_after_quest_finish(uid, now, &outcome);
        self.quest_finish_reply(
            uid,
            &entry,
            continued,
            outcome,
            activities,
            activity_notices,
        )
    }

    fn append_activity_battle(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        prepared: &mut dtnext_state::PlayerState,
    ) -> Result<(), ShardError> {
        let current = &mut self
            .players
            .get_mut(uid)
            .expect("prepared battle player")
            .player;
        let partitions = persist::changed_partitions(current, prepared);
        let payload = serde_json::to_vec(&serde_json::json!({
            "operation": operation,
            "partitions": partitions,
        }))
        .map_err(|error| ShardError::internal(error.to_string()))?;
        self.store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
            .append_checked(now, uid, persist::OP_USER_COMMIT_V2, &payload)
            .map_err(anyhow_to_shard)?;
        Ok(())
    }
}
