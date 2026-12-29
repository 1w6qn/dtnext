use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use dtnext_rules::activity_checkin::{self, CheckinAction};

use crate::{persist, ShardError, ShardResult, ShardStore, ShardWorker, OP_ACTIVITY_CHECKIN};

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
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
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
    pub(crate) fn activity_checkin(&mut self, uid: &str, now: i64, action: &CheckinAction) -> ShardResult {
        let operation = match action {
            CheckinAction::FloatParade { .. } => persist::OP_FLOAT_PARADE,
            _ => OP_ACTIVITY_CHECKIN,
        };
        self.request(uid, now, operation).commit_events_with(|receipt, player, package| {
            let package =
                package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理活动登录或签到请求"))?;
            let resources = receipt.resources();
            let totals = match action {
                CheckinAction::VersusSign { act_id: Some(id), .. }
                | CheckinAction::AllPlayerSync { activity_id: Some(id) }
                | CheckinAction::AllPlayerBehaviorReward { activity_id: Some(id), .. } => {
                    resources.checkin_totals.totals(id)
                }
                _ => None,
            };
            let releases = match action {
                CheckinAction::SwitchReward { activity_id: Some(id), .. } => {
                    resources.switch_releases.get(id)
                }
                _ => None,
            };
            let outcome = activity_checkin::claim(
                &mut player.player,
                package,
                now,
                action,
                releases,
                totals.as_ref(),
                rand::random(),
            )?;
            let reply = player.activity_checkin_response(action, &outcome.fields)?;
            if let Some((activity, counter)) = outcome.vote {
                receipt.add_counter(activity, counter, 1)?;
            }
            Ok(reply)
        })
    }
}

pub(crate) struct PreparedCounter(CheckinCounters);

impl PreparedCounter {
    pub(crate) fn prepare(
        worker: &ShardWorker,
        activity: &str,
        id: &str,
        increment: i64,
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
