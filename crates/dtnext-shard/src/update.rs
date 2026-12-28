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
    Ok(ShardReply::plain(body))
}

type ForcedPath<O> = fn(&O, bool) -> Option<Vec<&str>>;

enum PackageRule<C, O> {
    Plain(fn(PlayerEdit<'_>, &Package, i64, C) -> Result<O, RuleError>),
    WithUid(fn(PlayerEdit<'_>, &Package, i64, C, &str) -> Result<O, RuleError>),
    Seeded(fn(PlayerEdit<'_>, &Package, i64, C, u64) -> Result<O, RuleError>),
    Battle(fn(PlayerEdit<'_>, &Package, i64, C, String) -> Result<O, RuleError>),
    Training(fn(PlayerEdit<'_>, &Package, i64, C, String) -> Result<O, RuleError>),
}

enum UpdateRule<C, O> {
    WithPackage {
        name: &'static str,
        missing_package: &'static str,
        apply: PackageRule<C, O>,
        forced: Option<ForcedPath<O>>,
    },
    WithShardResources(fn(&mut ShardWorker, &str, i64, C, u16, Project<O>) -> ShardResult),
}

macro_rules! package_update {
    ($name:ident, $variant:ident $(, $arg:ty)?) => {
        pub const fn $name(
            policy: UpdatePolicy,
            name: &'static str,
            rule: fn(PlayerEdit<'_>, &Package, i64, C $(, $arg)?) -> Result<O, RuleError>,
            project: Project<O>,
        ) -> Self {
            Self {
                operation: policy.operation,
                rule: UpdateRule::WithPackage {
                    name,
                    missing_package: policy.missing_package,
                    apply: PackageRule::$variant(rule),
                    forced: None,
                },
                project,
            }
        }
    };
}

impl<C, O> PlayerUpdate<C, O> {
    package_update!(new, Plain);
    package_update!(with_uid, WithUid, &str);
    package_update!(seeded, Seeded, u64);
    package_update!(battle, Battle, String);
    package_update!(training, Training, String);

    pub fn force_path(mut self, path: ForcedPath<O>) -> Self {
        if let UpdateRule::WithPackage { forced, .. } = &mut self.rule {
            *forced = Some(path);
        }
        self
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

    fn command_name(&self) -> &'static str {
        match &self.update.rule {
            UpdateRule::WithPackage { name, .. } => name,
            UpdateRule::WithShardResources(_) => std::any::type_name::<C>().rsplit("::").next().unwrap(),
        }
    }

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        let Self { update, command } = self;
        match update.rule {
            UpdateRule::WithPackage { name, missing_package, apply, forced } => {
                worker.commit_update(uid, now, update.operation, name, update.project, forced, |player, package| {
                    let package = package.ok_or_else(|| ShardError::unavailable(missing_package))?;
                    Ok(match apply {
                        PackageRule::Plain(f) => f(player, package, now, command),
                        PackageRule::WithUid(f) => f(player, package, now, command, uid),
                        PackageRule::Seeded(f) => f(player, package, now, command, rand::random()),
                        PackageRule::Battle(f) => f(player, package, now, command, crate::random_battle_id()),
                        PackageRule::Training(f) => f(player, package, now, command, crate::training_battle_id(now, uid)),
                    }?)
                })
            }
            UpdateRule::WithShardResources(apply) => {
                apply(worker, uid, now, command, update.operation, update.project)
            }
        }
    }
}

impl ShardWorker {
    #[track_caller]
    fn commit_update<O>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        name: &'static str,
        project: Project<O>,
        forced: Option<ForcedPath<O>>,
        rule: impl FnOnce(PlayerEdit<'_>, Option<&Package>) -> Result<O, ShardError>,
    ) -> ShardResult {
        self.commit_event_request(uid, now, operation, |candidate, package| {
            candidate.player.record_rule(name);
            let version = candidate.player.version();
            let outcome = rule(PlayerEdit::new(&mut candidate.player), package)?;
            let delta = match forced.and_then(|path| path(&outcome, version != candidate.player.version())) {
                Some(path) => candidate.take_delta_part_with_forced(&[&path]),
                None => candidate.take_delta_part(),
            };
            project_reply(project, outcome, delta.as_bytes())
        })
    }
}
