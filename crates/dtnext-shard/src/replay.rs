//! 仅新玩家读取种子和内容包。恢复只消费已有快照与变更分区。
use super::partition_wal::{self, AppliedState};
use crate::resources::ShardResources;
use anyhow::{Context as _, Result};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use dtnext_store::wal::Record;
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) struct Context<'a> {
    initial_package: Option<&'a Package>,
}

impl<'a> Context<'a> {
    pub(super) fn from_resources(resources: &'a ShardResources) -> Self {
        Self { initial_package: resources.package.as_deref() }
    }

    pub(super) fn initial_package(&self) -> Option<&'a Package> {
        self.initial_package
    }
}

pub(super) fn validate_record(record: &Record) -> Result<()> {
    partition_wal::decode(record)?.validate()?;
    Ok(())
}

pub(super) fn snapshot_state(snapshot: &Value) -> Result<PlayerState> {
    PlayerState::from_save_shared(Arc::new(serde_json::to_vec(snapshot)?))
}

/// 整段回放独占候选态，任意一帧失败都丢弃它，无需为每条记录再复制一份。
pub(super) fn rebuild(
    uid: &str,
    mut state: Option<PlayerState>,
    records: impl Iterator<Item = Result<Record>>,
) -> Result<(PlayerState, bool)> {
    let mut full_save = false;
    for record in records {
        let record = record?;
        full_save |= apply(&mut state, &record)
            .with_context(|| format!("replay applied WAL seq {} for uid {uid}", record.seq))?;
    }
    let state = state.with_context(|| format!("missing initial player snapshot for uid {uid}"))?;
    Ok((state, full_save))
}

fn apply(state: &mut Option<PlayerState>, record: &Record) -> Result<bool> {
    let applied = partition_wal::decode(record)?;
    match applied {
        AppliedState::Partitions { partitions } => {
            let state = state.as_mut().with_context(|| {
                format!("player WAL has no initial applied snapshot for uid {}", record.uid)
            })?;
            for (key, value) in partitions {
                state.restore_partition(&key, value)?;
            }
            Ok(false)
        }
        AppliedState::Snapshot { ref snapshot } => {
            applied.validate()?;
            *state = Some(snapshot_state(snapshot)?);
            Ok(true)
        }
    }
}
