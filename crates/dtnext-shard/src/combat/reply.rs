use crate::{response, ShardError};
use dtnext_rules::StandardBattleFinishOutcome;

pub(crate) struct FinishFields {
    pub(crate) result: i64,
    pub(crate) ap_fail_return: i64,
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
            result: outcome.result,
            ap_fail_return: outcome.ap_fail_return,
            exp_scale: serde_json::to_vec(&outcome.exp_scale)?,
            gold_scale: serde_json::to_vec(&outcome.gold_scale)?,
            rewards: serde_json::to_vec(&outcome.rewards)?,
            first_rewards: serde_json::to_vec(&outcome.first_rewards)?,
            unlock_stages: serde_json::to_vec(&outcome.unlock_stages)?,
            unusual_rewards: serde_json::to_vec(&outcome.unusual_rewards)?,
            additional_rewards: serde_json::to_vec(&outcome.additional_rewards)?,
            furniture_rewards: serde_json::to_vec(&outcome.furniture_rewards)?,
        })
    }

    pub(crate) fn rejected() -> Self {
        Self {
            result: 1,
            ap_fail_return: 0,
            exp_scale: b"0".to_vec(),
            gold_scale: b"0".to_vec(),
            rewards: b"[]".to_vec(),
            first_rewards: b"[]".to_vec(),
            unlock_stages: b"[]".to_vec(),
            unusual_rewards: b"[]".to_vec(),
            additional_rewards: b"[]".to_vec(),
            furniture_rewards: b"[]".to_vec(),
        }
    }

    pub(super) fn campaign_body(
        &self,
        diamonds: &[u8],
        fee_before: i64,
        fee_after: i64,
        push: Option<&[u8]>,
        delta: &[u8],
    ) -> Vec<u8> {
        response::campaign_v2_battle_finish_body(
            self.result,
            self.ap_fail_return,
            &self.exp_scale,
            &self.gold_scale,
            &self.rewards,
            &self.first_rewards,
            &self.unlock_stages,
            &self.unusual_rewards,
            &self.additional_rewards,
            &self.furniture_rewards,
            b"[]",
            false,
            b"[]",
            b"[]",
            b"[]",
            diamonds,
            fee_before,
            fee_after,
            push,
            delta,
        )
    }

    pub(super) fn paradox_body(
        &self,
        push: Option<&[u8]>,
        delta: &[u8],
    ) -> Vec<u8> {
        response::char_build_addon_battle_finish_body(
            self.result,
            self.ap_fail_return,
            &self.exp_scale,
            &self.gold_scale,
            &self.rewards,
            &self.first_rewards,
            &self.unlock_stages,
            &self.unusual_rewards,
            &self.additional_rewards,
            &self.furniture_rewards,
            b"[]",
            false,
            b"[]",
            push,
            delta,
        )
    }
}
