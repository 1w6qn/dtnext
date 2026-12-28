use crate::{response, ShardError};
use dtnext_rules::StandardBattleFinishOutcome;

pub(crate) struct FinishFields {
    result: i64,
    ap_fail_return: i64,
    exp_scale: Vec<u8>,
    gold_scale: Vec<u8>,
    rewards: Vec<u8>,
    first_rewards: Vec<u8>,
    unlock_stages: Vec<u8>,
    unusual_rewards: Vec<u8>,
    override_rewards: Vec<u8>,
    additional_rewards: Vec<u8>,
    furniture_rewards: Vec<u8>,
}

// 普通关卡可退还门票，剿灭和悖论模拟省略此字段。活动专属字段紧随通用战报。
macro_rules! finish_body {
    ($fields:expr, $encoder:ident $(, ticket = $ticket:expr)? $(, override_drops = $bonus:expr)?; $($tail:expr),+ $(,)?) => {
        response::$encoder(
            $fields.result, $fields.ap_fail_return, $($ticket,)?
            &$fields.exp_scale, &$fields.gold_scale, &$fields.rewards, &$fields.first_rewards,
            &$fields.unlock_stages, &$fields.unusual_rewards, $($bonus,)? &$fields.additional_rewards,
            &$fields.furniture_rewards, $($tail),+
        )
    };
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
            override_rewards: serde_json::to_vec(&outcome.override_rewards)?,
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
            override_rewards: b"[]".to_vec(),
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
        finish_body!(self, combat_campaign_v2_battle_finish_body;
            diamonds, fee_before, fee_after, push, delta
        )
    }

    pub(super) fn paradox_body(
        &self,
        push: Option<&[u8]>,
        delta: &[u8],
    ) -> Vec<u8> {
        finish_body!(self, combat_char_build_addon_battle_finish_body; push, delta)
    }

    pub(crate) fn quest_body(
        &self,
        ticket: Option<&[u8]>,
        extra: Option<&[u8]>,
        hunt: Option<&[Vec<u8>; 3]>,
        push: Option<&[u8]>,
        delta: &[u8],
    ) -> Vec<u8> {
        match hunt {
            Some([regular, first, meal]) => finish_body!(
                self, activity_battle_act24side_battle_finish_body, ticket = ticket; push, regular, first, meal, delta
            ),
            None => finish_body!(
                self, combat_quest_battle_finish_body, ticket = ticket, override_drops = &self.override_rewards;
                push, extra, delta
            ),
        }
    }

    pub(crate) fn interlock_body(
        &self,
        trial: Option<(i64, &[u8])>,
        push: Option<&[u8]>,
        delta: &[u8],
    ) -> Vec<u8> {
        macro_rules! finish {
            ($encoder:ident $(, $drop:expr)*) => {
                response::$encoder(
                    self.result, self.ap_fail_return, &self.rewards, &self.unusual_rewards,
                    &self.additional_rewards, &self.furniture_rewards, &self.gold_scale,
                    &self.exp_scale, &self.first_rewards, &self.unlock_stages, $($drop,)* push, delta,
                )
            };
        }
        match trial {
            Some((basic, stages)) => finish!(interlock_final_battle_finish_body, basic, stages),
            None => finish!(interlock_battle_finish_body),
        }
    }
}
