use super::*;
use crate::activities::push;
use crate::commit::PlayerWrite;
use crate::timeline::Battle as BattleTrace;
use dtnext_rules::battle::continuous;
use dtnext_rules::StandardBattleFinishOutcome;
use dtnext_store::wal::AppendDurability;
use serde_json::Value;
use std::ops::ControlFlow;

mod activity;

mod receipt;
pub(super) use receipt::battle_receipt;
mod reply;
mod start;
pub(crate) use start::StartEntry;

use activity::BattleActivities;

struct FinishEntry<'a> {
    act24_id: Option<&'a str>,
    lone_trail: bool,
    continuing: bool,
}

struct QuestBattle<'a, Phase> {
    uid: &'a str,
    now: i64,
    candidate: PlayerState,
    phase: Phase,
}

struct Submitted<'a> {
    entry: FinishEntry<'a>,
    round: Option<continuous::Round>,
    receipt_key: Option<String>,
    next_battle_id: Option<String>,
}

struct Finished<'a> {
    submission: Submitted<'a>,
    outcome: StandardBattleFinishOutcome,
    activities: BattleActivities,
    multiple: bool,
    messages: Vec<Value>,
}

struct Ready {
    write: PlayerWrite,
    counter: Option<&'static str>,
}

impl QuestBattle<'_, Ready> {
    fn commit(self, worker: &mut ShardWorker) -> ShardResult<()> {
        let Self {
            uid,
            mut candidate,
            phase: Ready { write, counter },
            ..
        } = self;
        if let Some(counter) = counter {
            worker.commit_checkin_counter(
                uid,
                &mut candidate,
                dtnext_rules::activity_checkin::all_player::ACTIVITY_ID,
                counter,
                1,
                write,
            )?;
        } else {
            write.append(worker, uid, &mut candidate)?;
        }
        worker
            .players
            .get_mut(uid)
            .expect("prepared battle player")
            .publish_state(candidate);
        Ok(())
    }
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
        let phase = Submitted {
            entry,
            round,
            receipt_key,
            next_battle_id: continuing.then(|| training_battle_id(now, uid)),
        };
        let candidate = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        QuestBattle {
            uid,
            now,
            candidate,
            phase,
        }
        .finish(self, data, battle_data)?
        .settle(self)
    }
}

impl<'a> QuestBattle<'a, Submitted<'a>> {
    fn finish(
        self,
        worker: &ShardWorker,
        data: &str,
        battle_data: Option<&Value>,
    ) -> ShardResult<QuestBattle<'a, Finished<'a>>> {
        let Self {
            uid,
            now,
            candidate: mut prepared,
            phase: submission,
        } = self;
        let resources = &worker.resources;
        let package = resources.package.as_deref();
        let pending = dtnext_rules::ext::ext_get(&mut prepared, &["battle", "pendingBattle"]);
        let multiple = pending
            .as_ref()
            .is_some_and(|row| row.get("multipleTimes").is_some());
        let notices = dtnext_rules::system_push::RequestNotices::capture(&mut prepared);
        let mut outcome = dtnext_rules::battle::battle_finish(
            &mut prepared,
            package,
            now,
            data,
            battle_data,
            package
                .and_then(|p| p.rule_input::<dtnext_rules::battle::drop_patterns::DropPatterns>()),
        )?;
        let mut activities = if outcome.six_star_extra.is_some() {
            BattleActivities::default()
        } else {
            BattleActivities::settle(
                &mut prepared,
                resources,
                uid,
                now,
                pending.as_ref(),
                &mut outcome,
                worker.store.is_some(),
            )?
        };
        if outcome.six_star_extra.is_none() {
            social::record_battle_assist(
                &mut prepared,
                package,
                uid,
                now,
                pending.as_ref(),
                &outcome,
            )?;
        }
        let mut activity_notices = if outcome.applied && outcome.six_star_extra.is_none() {
            notices.take(&mut prepared)?
        } else {
            Vec::new()
        };
        if outcome.applied {
            let previous = &worker
                .players
                .get(uid)
                .expect("prepared battle player")
                .player;
            activity_notices.extend(dtnext_rules::push_refresh::reward_notices(
                previous,
                &mut prepared,
                package,
                Some(resources.shop.as_ref()),
                now,
            )?);
        }
        dtnext_rules::battle::journey::record_finish(
            &mut prepared,
            now,
            pending.as_ref(),
            &outcome,
        )?;
        let messages = ShardWorker::quest_finish_messages(
            submission.entry.act24_id,
            &mut outcome,
            &mut activities,
            activity_notices,
        );
        Ok(QuestBattle {
            uid,
            now,
            candidate: prepared,
            phase: Finished {
                submission,
                outcome,
                activities,
                multiple,
                messages,
            },
        })
    }
}

impl QuestBattle<'_, Finished<'_>> {
    fn settle(self, worker: &mut ShardWorker) -> ShardResult {
        let Self {
            uid,
            now,
            candidate: mut prepared,
            phase,
        } = self;
        let Finished {
            submission,
            mut outcome,
            activities,
            multiple,
            mut messages,
        } = phase;
        let Submitted {
            entry,
            round,
            receipt_key,
            next_battle_id,
        } = submission;
        let was_continuous = round.is_some();
        let package = worker.resources.package.as_deref();
        let trace = BattleTrace::finish(&outcome);
        let continued = match (round, package) {
            (Some(round), Some(package)) if outcome.applied => {
                let receipt = continuous::advance(
                    round,
                    &mut prepared,
                    package,
                    now,
                    &mut outcome,
                    next_battle_id.as_deref().unwrap_or(""),
                    &mut messages,
                )?;
                continuous::remember_delta(&mut prepared)?;
                Some(receipt)
            }
            _ => None,
        };
        let push = push::encode(messages)?;
        let reply = reply::FinishReply::prepare(&entry, continued, &outcome)?;
        if let Some(key) = receipt_key.filter(|_| outcome.applied && !was_continuous) {
            entry.remember_receipt(&mut prepared, &reply, &key)?;
        }
        if activities.checkin_counter.is_some() || outcome.applied {
            let counter = activities.checkin_counter;
            let write = if counter.is_some() {
                PlayerWrite::joint(now, persist::OP_PLAYER_AUX)
            } else {
                let op = activities.operation(
                    package,
                    now,
                    &outcome,
                    was_continuous || multiple,
                    entry.act24_id.is_some(),
                    worker.store.is_some(),
                );
                PlayerWrite::new(now, op, AppendDurability::Flush)
            };
            let phase = Ready {
                write: write.with_battle(trace),
                counter,
            };
            QuestBattle {
                uid,
                now,
                candidate: prepared,
                phase,
            }
            .commit(worker)?;
            if let Some(stats) = outcome.drop_coverage.as_ref() {
                tracing::info!(
                    stage = outcome.stage_id.as_deref().unwrap_or_default(),
                    sampled = stats.sampled,
                    unconfigured = stats.unconfigured,
                    unavailable = stats.unavailable,
                    uncovered = stats.uncovered,
                    incompatible = stats.incompatible,
                    "stage drop coverage"
                );
            }
        }
        if outcome.six_star_extra.is_none() {
            worker.refresh_after_quest_finish(uid, now, &outcome);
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
        let part = worker.take_player_delta_part(uid)?;
        Ok(ShardReply::plain(reply.body(push.as_deref(), &part)))
    }
}
