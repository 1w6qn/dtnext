//! 普通关卡与活动共用的战斗提交。

use super::*;
use dtnext_rules::battle::continuous;
use dtnext_rules::StandardBattleFinishOutcome;
use serde_json::Value;
use std::ops::ControlFlow;

mod activity;

mod receipt;
pub(super) use receipt::battle_receipt;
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
        let notices = dtnext_rules::system_push::RequestNotices::capture(&mut prepared);
        let mut outcome = dtnext_rules::battle::battle_finish_with_patterns(
            &mut prepared,
            package,
            now,
            data,
            battle_data,
            resources.stage_drop_patterns.as_ref(),
        )?;
        let mut activities = if outcome.six_star_extra.is_some() {
            BattleActivities::default()
        } else { BattleActivities::settle(
            &mut prepared,
            &resources,
            uid,
            now,
            pending.as_ref(),
            &mut outcome,
            self.store.is_some(),
        )? };
        if outcome.six_star_extra.is_none() {
            social::record_battle_assist(&mut prepared, package, uid, now, pending.as_ref(), &outcome)?;
        }
        let mut activity_notices = if outcome.applied && outcome.six_star_extra.is_none() {
            notices.take(&mut prepared)?
        } else {
            Vec::new()
        };
        if outcome.applied {
            let previous = &self.players.get(uid).expect("prepared battle player").player;
            activity_notices.extend(dtnext_rules::push_refresh::reward_notices(
                previous, &mut prepared, package, resources.shop.as_deref(), now,
            )?);
        }
        dtnext_rules::battle::journey::record_finish(&mut prepared, now, pending.as_ref(), &outcome)?;
        let mut push = Self::quest_finish_push(act24_id, &mut outcome, &mut activities, activity_notices)?;
        let continued = match (round, package) {
            (Some(round), Some(package)) if outcome.applied => {
                let mut notices: Vec<Value> = push.as_deref()
                    .map(serde_json::from_slice).transpose()?.unwrap_or_default();
                let receipt = continuous::advance(
                    round,
                    &mut prepared,
                    package,
                    now,
                    &mut outcome,
                    next_battle_id.as_deref().unwrap_or(""),
                    &mut notices,
                )?;
                push = crate::activities::push::append_encoded(None, notices)?;
                continuous::remember_delta(&mut prepared)?;
                Some(receipt)
            }
            _ => None,
        };
        let reply = reply::FinishReply::prepare(&entry, continued, &outcome)?;
        if let Some(key) = receipt_key.filter(|_| outcome.applied && !was_continuous) {
            entry.remember_receipt(&mut prepared, &reply, &key)?;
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
            self.append_player_result(uid, now, operation, &mut prepared)?;
        }
        if activities.checkin_counter.is_some() || outcome.applied {
            self.players
                .get_mut(uid)
                .expect("prepared battle player")
                .publish_state(prepared);
            if let Some(stats) = outcome.drop_coverage.as_ref() {
                tracing::info!(
                    stage = outcome.stage_id.as_deref().unwrap_or_default(),
                    sampled = stats.sampled, unconfigured = stats.unconfigured,
                    unavailable = stats.unavailable, uncovered = stats.uncovered,
                    incompatible = stats.incompatible, "stage drop coverage"
                );
            }
        }
        if outcome.six_star_extra.is_none() {
            self.refresh_after_quest_finish(uid, now, &outcome);
        }
        if !entry.continuing {
            tracing::info!(
                stage_id = outcome.stage_id.as_deref().unwrap_or(""),
                applied = outcome.applied,
                result = outcome.result,
                complete_state = outcome.complete_state,
                "quest battleFinish"
            );
        }
        let part = self.take_player_delta_part(uid);
        Ok(ShardReply::plain(reply.body(push.as_deref(), &part)))
    }

}
