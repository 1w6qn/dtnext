use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{Act21Side, Act21SideCommand};

crate::bindings::scoped_commands! {
    Act21Side(req) { group_id: req.group_id, command } {
        siracusa_map_avg_item_card_gain: SiracusaMapAvgItemCardGainRequest =>
            Act21SideCommand::AvgItemCardGain { task_id: req.task_id, item_card_id: req.item_card_id };
        siracusa_map_avg_option_select: SiracusaMapAvgOptionSelectRequest =>
            Act21SideCommand::AvgOptionSelect { task_id: req.task_id, option_id: req.option_id };
        siracusa_map_avg_task_finish: SiracusaMapAvgTaskFinishRequest =>
            Act21SideCommand::AvgTaskFinish { task_id: req.task_id };
        siracusa_map_card_select: SiracusaMapCharCardSelectRequest =>
            Act21SideCommand::CardSelect { card_id: req.card_id.unwrap_or_default() };
        siracusa_map_opera_comment_like: SiracusaMapOperaCommentLikeRequest =>
            Act21SideCommand::OperaCommentLike { opera_id: req.opera_id, comment_id: req.comment_id };
        siracusa_map_task_ring_gain_reward: SiracusaTaskRingGainRewardRequest =>
            Act21SideCommand::TaskRingGainReward { task_ring_id: req.task_ring_id };
    }
}
