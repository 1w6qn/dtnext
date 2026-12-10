use dtnext_data::Package;
use dtnext_rules::{PlayerEdit, RuleError};

use crate::execution::{Operation, Periods};
use crate::{PlayerOperation, ShardError, ShardReply, ShardResult, ShardWorker};

mod shop;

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
    operation: u16,
    rule: UpdateRule<C, O>,
    project: Project<O>,
}

type Project<O> = fn(O, &[u8]) -> Result<Vec<u8>, serde_json::Error>;

fn project_reply<O>(project: Project<O>, outcome: O, delta: &[u8]) -> ShardResult {
    let body = project(outcome, delta).map_err(|error| ShardError::internal(error.to_string()))?;
    Ok(ShardReply { bytes: body.into(), gzip: false })
}

enum UpdateRule<C, O> {
    WithPackage {
        missing_package: &'static str,
        apply: fn(PlayerEdit<'_>, &Package, i64, C) -> Result<O, RuleError>,
    },
    WithShardResources(fn(&mut ShardWorker, &str, i64, C, u16, Project<O>) -> ShardResult),
}

impl<C, O> PlayerUpdate<C, O> {
    pub const fn new(
        policy: UpdatePolicy,
        rule: fn(PlayerEdit<'_>, &Package, i64, C) -> Result<O, RuleError>,
        project: fn(O, &[u8]) -> Result<Vec<u8>, serde_json::Error>,
    ) -> Self {
        Self {
            operation: policy.operation,
            rule: UpdateRule::WithPackage { missing_package: policy.missing_package, apply: rule },
            project,
        }
    }

    pub fn bind(self, command: C) -> impl PlayerOperation<Output = ShardReply>
    where
        C: Send + 'static,
        O: 'static,
    {
        BoundUpdate { update: self, command }
    }
}

struct BoundUpdate<C, O> {
    update: PlayerUpdate<C, O>,
    command: C,
}

impl<C: Send + 'static, O: 'static> Operation for BoundUpdate<C, O> {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Ordinary;

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        let Self { update, command } = self;
        match update.rule {
            UpdateRule::WithPackage { missing_package, apply } => {
                worker.commit_update(uid, now, update.operation, update.project, |player, package| {
                    let package = package.ok_or_else(|| ShardError::unavailable(missing_package))?;
                    Ok(apply(player, package, now, command)?)
                })
            }
            UpdateRule::WithShardResources(apply) => {
                apply(worker, uid, now, command, update.operation, update.project)
            }
        }
    }
}

impl ShardWorker {
    fn commit_update<O>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        project: Project<O>,
        rule: impl FnOnce(PlayerEdit<'_>, Option<&Package>) -> Result<O, ShardError>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, operation, |candidate, package| {
            let outcome = rule(PlayerEdit::new(&mut candidate.player), package)?;
            let delta = candidate.take_delta_part();
            project_reply(project, outcome, delta.as_bytes())
        })
    }
}
