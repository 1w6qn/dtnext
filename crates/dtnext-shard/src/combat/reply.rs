//! Shared encoded settlement fields. Each mode retains its own wire envelope.

use crate::{ShardError, ShardWorker};
use dtnext_rules::StandardBattleFinishOutcome;

pub(crate) struct FinishFields {
    pub(crate) exp_scale: Vec<u8>,
    pub(crate) gold_scale: Vec<u8>,
    pub(crate) rewards: Vec<u8>,
    pub(crate) first_rewards: Vec<u8>,
    pub(crate) unlock_stages: Vec<u8>,
    pub(crate) unusual_rewards: Vec<u8>,
    pub(crate) additional_rewards: Vec<u8>,
    pub(crate) furniture_rewards: Vec<u8>,
}

impl FinishFields {
    pub(crate) fn encode(outcome: &StandardBattleFinishOutcome) -> Result<Self, ShardError> {
        Ok(Self {
            exp_scale: serde_json::to_vec(&outcome.exp_scale).unwrap_or_default(),
            gold_scale: serde_json::to_vec(&outcome.gold_scale).unwrap_or_default(),
            rewards: ShardWorker::granted_items_json(&outcome.rewards)?,
            first_rewards: ShardWorker::granted_items_json(&outcome.first_rewards)?,
            unlock_stages: serde_json::to_vec(&outcome.unlock_stages).unwrap_or_default(),
            unusual_rewards: ShardWorker::granted_items_json(&outcome.unusual_rewards)?,
            additional_rewards: ShardWorker::granted_items_json(&outcome.additional_rewards)?,
            furniture_rewards: ShardWorker::granted_items_json(&outcome.furniture_rewards)?,
        })
    }

    pub(crate) fn item_return(
        outcome: &StandardBattleFinishOutcome,
    ) -> Result<Option<Vec<u8>>, ShardError> {
        outcome
            .item_return
            .as_ref()
            .map(|item| serde_json::to_vec(&[item.to_json()]))
            .transpose()
            .map_err(|error| ShardError::internal(error.to_string()))
    }
}