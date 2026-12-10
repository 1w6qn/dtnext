//! Strict applied-state recovery. No game rule, RNG, clock or content lookup runs here.
use super::{partition_wal, PlayerState};
use crate::resources::ShardResources;
use dtnext_store::wal::Record;
use dtnext_data::Package;
#[derive(Clone, Copy)]
pub(super) struct Context<'a> { initial_package: Option<&'a Package> }
impl<'a> Context<'a> {
    pub(super) fn from_resources(resources: &'a ShardResources) -> Self { Self { initial_package: resources.package.as_deref() } }
    /// Fresh seeds only. Applied-record recovery never calls this accessor.
    pub(super) fn initial_package(&self) -> Option<&'a Package> { self.initial_package }

    pub(super) fn apply(&self, state: &mut PlayerState, record: &Record) -> anyhow::Result<()> {
        anyhow::ensure!(record.op == partition_wal::OP_APPLIED, "unsupported source-intent WAL op {} at seq {}", record.op, record.seq);
        partition_wal::replay(state, partition_wal::decode(&record.payload)?)
    }
}
pub(super) fn validate_pending_formats(records: impl IntoIterator<Item = anyhow::Result<Record>>) -> anyhow::Result<()> {
    for record in records {
        let record = record?;
        anyhow::ensure!(record.op == partition_wal::OP_APPLIED, "unsupported legacy WAL op {} at seq {}", record.op, record.seq);
        partition_wal::decode(&record.payload)?;
    }
    Ok(())
}