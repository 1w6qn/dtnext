use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use dtnext_rules::activity_checkin::float_parade;

use super::{anyhow_to_shard, persist, PlayerState, ShardError, ShardStore, ShardWorker};

const COUNTERS_KEY: &str = "activity-checkin:counters";

type Counters = BTreeMap<String, i64>;
type CheckinCounters = BTreeMap<String, Counters>;

/// 各分片发布已随玩家状态提交到本片状态库的计数。
pub(super) struct CheckinTotals(Mutex<Vec<Option<CheckinCounters>>>);

impl CheckinTotals {
    pub(super) fn new(shards: usize) -> Self {
        Self(Mutex::new(vec![None; shards]))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Option<CheckinCounters>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn init_memory(&self, shard_id: usize) {
        self.lock()[shard_id] = Some(CheckinCounters::new());
    }

    pub(super) fn load(&self, shard_id: usize, store: &ShardStore) -> anyhow::Result<()> {
        let counters = store
            .aux_get(COUNTERS_KEY)?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()?
            .unwrap_or_default();
        self.lock()[shard_id] = Some(counters);
        Ok(())
    }

    pub(super) fn totals(&self, activity_id: &str) -> Option<Counters> {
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
    pub(super) fn refresh_float_parade(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        if !float_parade::has_active(&package, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_FLOAT_PARADE, |player, _| {
            float_parade::refresh(&mut player.player, &package, now)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn checkin_totals(&self, activity_id: &str) -> Option<Counters> {
        self.resources.checkin_totals.totals(activity_id)
    }

    pub(super) fn commit_checkin_counter(
        &mut self,
        uid: &str,
        state: &mut PlayerState,
        activity_id: &str,
        counter_id: &str,
        increment: i64,
    ) -> Result<(), ShardError> {
        let totals = &self.resources.checkin_totals;
        let mut counters = totals.lock()[self.shard_id]
            .clone()
            .ok_or_else(|| ShardError::unavailable("本分片的签到活动统计不可用"))?;
        let counter = counters
            .entry(activity_id.to_owned())
            .or_default()
            .entry(counter_id.to_owned())
            .or_default();
        *counter = counter.saturating_add(increment);
        if let Some(store) = self.store.as_mut() {
            let bytes = serde_json::to_vec(&counters)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            store
                .save_player_and_aux_durable(uid, state, (COUNTERS_KEY.to_owned(), bytes))
                .map_err(anyhow_to_shard)?;
        }
        totals.lock()[self.shard_id] = Some(counters);
        Ok(())
    }
}
