use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use dtnext_rules::activity_checkin::{float_parade, CheckinAction};

use crate::{
    persist, Package, PlayerState, PlayerWorker, ShardError, ShardResult,
    ShardStore, ShardWorker, OP_ACTIVITY_CHECKIN,
};

const COUNTERS_KEY: &str = "activity-checkin:counters";

type Counters = BTreeMap<String, i64>;
type CheckinCounters = BTreeMap<String, Counters>;

/// 各分片发布已随玩家状态提交到本片状态库的计数。
pub(crate) struct CheckinTotals(Mutex<Vec<Option<CheckinCounters>>>);

impl CheckinTotals {
    pub(crate) fn new(shards: usize) -> Self {
        Self(Mutex::new(vec![None; shards]))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Option<CheckinCounters>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn init_memory(&self, shard_id: usize) {
        self.lock()[shard_id] = Some(CheckinCounters::new());
    }

    pub(crate) fn load(&self, shard_id: usize, store: &ShardStore) -> anyhow::Result<()> {
        let counters = store
            .aux_get(COUNTERS_KEY)?
            .map(|bytes| dtnext_json::from_slice(&bytes))
            .transpose()?
            .unwrap_or_default();
        self.lock()[shard_id] = Some(counters);
        Ok(())
    }

    pub(crate) fn totals(&self, activity_id: &str) -> Option<Counters> {
        let shards = self.lock();
        let mut totals = Counters::new();
        for shard in shards.iter() {
            let shard = shard.as_ref()?;
            if let Some(counters) = shard.get(activity_id) {
                for (key, count) in counters {
                    let total = totals.entry(key.clone()).or_default();
                    *total = total.saturating_add(*count);
                }
            }
        }
        Some(totals)
    }
}

impl ShardWorker {
    fn commit_activity_vote_request(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        taste_choice: i64,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let (counter, field) = match taste_choice {
            1 => ("sweet", "sweetVote"),
            2 => ("salty", "saltyVote"),
            _ => return self.commit_event_request(uid, now, OP_ACTIVITY_CHECKIN, action),
        };
        let read = |state: &mut PlayerState| {
            state.get_i64_or_zero(&["activity", "CHECKIN_VS", activity_id, field])
        };
        let mut write = crate::commit::PlayerWrite::ordinary(now, OP_ACTIVITY_CHECKIN);
        self.commit_staged_request(
            uid,
            Self::with_request_notices(|player, package| {
                let before = read(&mut player.player);
                Ok((action(player, package)?, before))
            }),
            |worker, staged, ((mut reply, before), events)| {
                reply.attach_push_batches(events, worker.reward_notices(uid, staged, now)?, true)?;
                let increment = read(staged).saturating_sub(before);
                if increment > 0 {
                    write = write.with_counter(worker, activity_id, counter, increment)?;
                }
                Ok((reply, write))
            },
        )
    }

    pub(crate) fn activity_checkin(
        &mut self,
        uid: &str,
        now: i64,
        action: &CheckinAction,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let totals = match action {
            CheckinAction::VersusSign {
                act_id: Some(id), ..
            }
            | CheckinAction::AllPlayerSync {
                activity_id: Some(id),
            }
            | CheckinAction::AllPlayerBehaviorReward {
                activity_id: Some(id),
                ..
            } => self.checkin_totals(id),
            _ => None,
        };
        let switch_releases = match action {
            CheckinAction::SwitchReward {
                activity_id: Some(id),
                ..
            } => resources.switch_releases.get(id),
            _ => None,
        };
        let seed = rand::random::<u64>();
        let apply = |player: &mut PlayerWorker, package: Option<&Package>| {
            player.activity_checkin_response(
                now,
                action,
                package,
                switch_releases,
                totals.as_ref(),
                seed,
            )
        };
        match action {
            CheckinAction::VersusSign {
                act_id: Some(id),
                taste_choice: Some(choice),
            } => self.commit_activity_vote_request(uid, now, id, *choice, apply),
            CheckinAction::FloatParade { .. } => {
                self.commit_event_request(uid, now, persist::OP_FLOAT_PARADE, apply)
            }
            _ => self.commit_event_request(uid, now, OP_ACTIVITY_CHECKIN, apply),
        }
    }

    pub(crate) fn refresh_float_parade(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_open_activity(
            uid,
            now,
            persist::OP_FLOAT_PARADE,
            float_parade::has_active,
            float_parade::refresh,
        )
    }

    fn checkin_totals(&self, activity_id: &str) -> Option<Counters> {
        self.resources.checkin_totals.totals(activity_id)
    }

}

pub(crate) struct PreparedCounter(CheckinCounters);

impl PreparedCounter {
    pub(crate) fn prepare(
        worker: &ShardWorker, activity: &str, id: &str, increment: i64,
    ) -> ShardResult<Self> {
        let mut counters = worker.resources.checkin_totals.lock()[worker.shard_id]
            .clone()
            .ok_or_else(|| ShardError::unavailable("本分片的签到活动统计不可用"))?;
        let count = counters.entry(activity.to_owned()).or_default().entry(id.to_owned()).or_default();
        *count = count.saturating_add(increment);
        Ok(Self(counters))
    }

    pub(crate) fn row(&self) -> ShardResult<(String, Vec<u8>)> {
        Ok((COUNTERS_KEY.to_owned(), serde_json::to_vec(&self.0)?))
    }

    pub(crate) fn publish(self, worker: &ShardWorker) {
        worker.resources.checkin_totals.lock()[worker.shard_id] = Some(self.0);
    }
}
