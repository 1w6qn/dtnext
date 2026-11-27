use dtnext_rules::act12d6;
use serde_json::{Value, to_vec};

use super::{
    Act12D6Command, ShardError, ShardResult, ShardWorker, persist, random_battle_id, response,
};

impl ShardWorker {
    pub(super) fn refresh_act12d6(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT12D6, |player, package| {
            if let Some(package) = package {
                act12d6::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act12d6_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act12D6Command,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT12D6, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("灰蕈迷境内容包不可用"))?;
            let encoder = Reply::for_command(&command);
            let nonce = match command {
                Act12D6Command::Create { .. } | Act12D6Command::BattleStart { .. } => {
                    random_battle_id()
                }
                _ => String::new(),
            };
            let value = act12d6::execute(
                &mut player.player,
                package,
                now,
                activity_id,
                command,
                &nonce,
            )?;
            Self::tower_bytes(encoder.encode(&value, player.take_delta_part().as_bytes())?)
        })
    }
}

enum Reply {
    Delta(fn(Option<&[u8]>, &[u8]) -> Vec<u8>),
    Field(&'static str, fn(&[u8], Option<&[u8]>, &[u8]) -> Vec<u8>),
    Settlement,
    BattleStart,
    BattleEnd,
}

impl Reply {
    fn for_command(command: &Act12D6Command) -> Self {
        use Act12D6Command::*;
        match command {
            Create { .. } => Self::Delta(response::act12d6_create_game_body),
            GiveUp => Self::Delta(response::act12d6_give_up_game_body),
            Finish => Self::Settlement,
            Upgrade { .. } => Self::Field("result", response::act12d6_upgrade_out_buff_body),
            Claim { .. } => Self::Field("items", response::act12d6_milestone_reward_body),
            ClaimAll => Self::Field("items", response::act12d6_milestone_reward_try_best_body),
            ChooseInitialRelic { .. } => {
                Self::Field("items", response::act12d6_choose_initial_relic_body)
            }
            ChooseInitialScene { .. } => {
                Self::Field("items", response::act12d6_choose_initial_scene_body)
            }
            ChooseInitialRecruit { .. } => {
                Self::Field("items", response::act12d6_choose_initial_recruit_body)
            }
            MoveTo { .. } => Self::Delta(response::act12d6_move_to_body),
            FinishNode => Self::Delta(response::act12d6_finish_node_body),
            BuyGoods { .. } => Self::Field("items", response::act12d6_buy_goods_body),
            SelectReward { .. } => Self::Field("items", response::act12d6_select_reward_body),
            SelectChoice { .. } => Self::Field("items", response::act12d6_select_choice_body),
            ActivateTicket { .. } => Self::Delta(response::act12d6_activate_ticket_body),
            RecruitChar { .. } => Self::Field("chars", response::act12d6_recruit_char_body),
            UpgradeChar { .. } => Self::Field("chars", response::act12d6_upgrade_char_body),
            BattleStart { .. } => Self::BattleStart,
            BattleEnd { .. } => Self::BattleEnd,
        }
    }

    fn encode(self, value: &Value, delta: &[u8]) -> Result<Vec<u8>, ShardError> {
        let number = |key: &str| value[key].as_i64().unwrap_or_default();
        let raw = |key: &str| {
            to_vec(&value[key]).map_err(|error| ShardError::internal(error.to_string()))
        };
        Ok(match self {
            Self::Delta(encode) => encode(None, delta),
            Self::Field(key, encode) => encode(&raw(key)?, None, delta),
            Self::Settlement => response::act12d6_finish_game_body(
                number("buffToken"),
                number("milestoneToken"),
                number("unlockRelicBuffToken"),
                number("unlockRelicMilestoneToken"),
                None,
                delta,
            ),
            Self::BattleStart => response::act12d6_battle_start_body(
                number("result"),
                &raw("battleId")?,
                number("chestEnemy"),
                None,
                delta,
            ),
            Self::BattleEnd => response::act12d6_battle_end_body(
                number("result"),
                number("apFailReturn"),
                &raw("rewards")?,
                &raw("unusualRewards")?,
                &raw("additionalRewards")?,
                &raw("diamondMaterialRewards")?,
                &raw("furnitureRewards")?,
                None,
                delta,
            ),
        })
    }
}
