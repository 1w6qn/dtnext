use dtnext_rules::act21side::{self, Command};

use crate::response;

activity_operation! {
    Act21Side { group_id: String, command: Command }
    [OP_ACT21SIDE, "叙拉古人内容包不可用"] |player, package, uid, now| {
        let group_id = group_id.as_str();
        let delta_body: Option<fn(&[u8]) -> Vec<u8>> = match &command {
            Command::AvgItemCardGain { .. } => {
                Some(response::siracusa_map_avg_item_card_gain_body)
            }
            Command::AvgOptionSelect { .. } => {
                Some(response::siracusa_map_avg_option_select_body)
            }
            Command::AvgTaskFinish { .. } => Some(response::siracusa_map_avg_task_finish_body),
            Command::CardSelect { .. } => Some(response::siracusa_map_card_select_body),
            Command::OperaCommentLike { .. } => {
                Some(response::siracusa_map_opera_comment_like_body)
            }
            Command::TaskRingGainReward { .. } => None,
        };
        let items = act21side::execute(&mut player.player, package, now, group_id, command)?;
        let delta = player.take_delta_part();
        let bytes = if let Some(encode) = delta_body {
            encode(delta.as_bytes())
        } else {
            let items = serde_json::to_vec(&items)?;
            response::siracusa_map_task_ring_gain_reward_body(&items, delta.as_bytes())
        };
        Ok(bytes)
    }
}
