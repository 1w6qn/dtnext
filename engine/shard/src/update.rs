use dtnext_data::Package;
use dtnext_rules::PlayerEdit;

use crate::execution::{Operation, Periods};
use crate::resources::ShardResources;
use crate::{PlayerOperation, ShardError, ShardReply, ShardResult, ShardWorker};

mod shop;

pub struct UpdatePolicy {
    operation: u16,
    missing_package: &'static str,
}

impl UpdatePolicy {
    pub const fn ordinary(operation: u16, missing_package: &'static str) -> Self {
        Self { operation, missing_package }
    }

    pub fn package<'a>(&self, inputs: &UpdateInputs<'a>) -> ShardResult<&'a Package> {
        inputs.resources.package.as_deref().ok_or_else(|| ShardError::unavailable(self.missing_package))
    }

    pub fn update<C, O>(
        &self,
        name: &'static str,
        apply: Apply<C, O>,
        project: Project<O>,
    ) -> PlayerUpdate<C, O> {
        PlayerUpdate::new(self.operation, name, apply, project)
    }
}

pub struct UpdateInputs<'a> {
    pub now: i64,
    uid: &'a str,
    resources: &'a ShardResources,
    free_cash: bool,
}

impl<'a> UpdateInputs<'a> {
    pub fn uid(&self) -> &'a str {
        self.uid
    }

    pub fn seed(&self) -> u64 {
        rand::random()
    }

    pub fn battle_id(&self) -> String {
        crate::random_battle_id()
    }

    pub fn training_battle_id(&self) -> String {
        crate::training_battle_id(self.now, self.uid)
    }
}

type Apply<C, O> = fn(PlayerEdit<'_>, UpdateInputs<'_>, C) -> ShardResult<O>;
type Project<O> = fn(O, &[u8]) -> Result<Vec<u8>, serde_json::Error>;
type ForcedPath<O> = fn(&O, bool) -> Option<Vec<&str>>;
type Prepare<C, O> = fn(&mut ShardWorker, &str, i64, &C, Project<O>) -> ShardResult<Option<ShardReply>>;

fn project_reply<O>(project: Project<O>, outcome: O, delta: &[u8]) -> ShardResult {
    Ok(ShardReply::plain(project(outcome, delta)?))
}

pub struct PlayerUpdate<C, O> {
    operation: u16,
    name: &'static str,
    prepare: Option<Prepare<C, O>>,
    apply: Apply<C, O>,
    project: Project<O>,
    forced: Option<ForcedPath<O>>,
}

impl<C, O> PlayerUpdate<C, O> {
    fn new(operation: u16, name: &'static str, apply: Apply<C, O>, project: Project<O>) -> Self {
        Self { operation, name, apply, project, prepare: None, forced: None }
    }

    fn prepare(mut self, prepare: Prepare<C, O>) -> Self {
        self.prepare = Some(prepare);
        self
    }

    pub fn force_path(mut self, path: ForcedPath<O>) -> Self {
        self.forced = Some(path);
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
        self.update.name
    }

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        let Self { update, command } = self;
        if let Some(prepare) = update.prepare {
            if let Some(reply) = prepare(worker, uid, now, &command, update.project)? {
                return Ok(reply);
            }
        }
        let free_cash = worker.shop_free_cash;
        worker.request(uid, now, update.operation).commit_events_with(|receipt, candidate, _| {
            let inputs = UpdateInputs { uid, now, resources: receipt.resources(), free_cash };
            let state = &mut candidate.player;
            state.record_rule(update.name);
            let version = state.version();
            let outcome = (update.apply)(PlayerEdit::new(state), inputs, command)?;
            let forced = update.forced.and_then(|path| path(&outcome, version != state.version()));
            let delta = match forced {
                Some(path) => candidate.take_delta_part_with_forced(&[&path]),
                None => candidate.take_delta_part(),
            };
            project_reply(update.project, outcome, delta.as_bytes())
        })
    }
}
