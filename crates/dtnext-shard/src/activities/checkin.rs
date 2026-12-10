use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use dtnext_rules::activity_checkin::{float_parade, CheckinAction};

use crate::{
    anyhow_to_shard, persist, Package, PlayerState, PlayerWorker, ShardError, ShardResult,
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
    pub(crate) fn activity_checkin(
        &mut self,
        uid: &str,
        now: i64,
        action: &CheckinAction,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let totals = match action {
            CheckinAction::VersusSign { act_id: Some(id), .. }
            | CheckinAction::AllPlayerSync { activity_id: Some(id) }
            | CheckinAction::AllPlayerBehaviorReward { activity_id: Some(id), .. } => self.checkin_totals(id),
            _ => None,
        };
        let switch_releases = match action {
            CheckinAction::SwitchReward { activity_id: Some(id), .. } => resources.switch_releases.get(id),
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
            CheckinAction::VersusSign { act_id: Some(id), taste_choice: Some(choice) } =>
                self.commit_activity_vote_request(uid, now, id, *choice, apply),
            CheckinAction::FloatParade { .. } =>
                self.commit_user_request_checked(uid, now, persist::OP_FLOAT_PARADE, apply),
            _ => self.commit_user_request_checked(uid, now, OP_ACTIVITY_CHECKIN, apply),
        }
    }

    pub(crate) fn refresh_float_parade(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        if !float_parade::has_active(&package, now) {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, persist::OP_FLOAT_PARADE, float_parade::refresh)
    }

    fn checkin_totals(&self, activity_id: &str) -> Option<Counters> {
        self.resources.checkin_totals.totals(activity_id)
    }

    pub(crate) fn commit_checkin_counter(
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
