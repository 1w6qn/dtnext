use dtnext_data::Package;
use dtnext_rules::{PlayerEdit, RuleError};

use crate::{ShardError, ShardReply, ShardResult, ShardWorker};

pub struct UpdatePolicy {
    operation: u16,
    missing_package: &'static str,
}

impl UpdatePolicy {
    /// 社交和任务周期分别前置提交。业务变更在有存储时以 Flush 追加，也支持内存分片。
    pub const fn ordinary(operation: u16, missing_package: &'static str) -> Self {
        Self { operation, missing_package }
    }
}

pub struct PlayerUpdate<C, O> {
    policy: UpdatePolicy,
    rule: fn(PlayerEdit<'_>, &Package, i64, C) -> Result<O, RuleError>,
    project: fn(O, &[u8]) -> Result<Vec<u8>, serde_json::Error>,
}

impl<C, O> PlayerUpdate<C, O> {
    pub const fn new(
        policy: UpdatePolicy,
        rule: fn(PlayerEdit<'_>, &Package, i64, C) -> Result<O, RuleError>,
        project: fn(O, &[u8]) -> Result<Vec<u8>, serde_json::Error>,
    ) -> Self {
        Self { policy, rule, project }
    }

    pub(super) fn execute(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        now: i64,
        command: C,
    ) -> ShardResult {
        worker.prepare_social_period(uid, now)?;
        worker.prepare_mission_period(uid, now)?;
        worker.commit_user_request_checked(uid, now, self.policy.operation, |candidate, package| {
            let package = package
                .ok_or_else(|| ShardError::unavailable(self.policy.missing_package))?;
            let outcome = (self.rule)(PlayerEdit::new(&mut candidate.player), package, now, command)?;
            let delta = candidate.take_delta_part();
            let body = (self.project)(outcome, delta.as_bytes())
                .map_err(|error| ShardError::internal(error.to_string()))?;
            Ok(ShardReply { bytes: body.into(), gzip: false })
        })
    }
}
