use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{Act21Side, Act21SideCommand};

pub(crate) async fn siracusa_map_avg_item_card_gain(
    ctx: PostContext<'_>,
    req: request::SiracusaMapAvgItemCardGainRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act21Side {
            group_id: req.group_id,
            command: Act21SideCommand::AvgItemCardGain {
                task_id: req.task_id,
                item_card_id: req.item_card_id,
            },
        })
        .await
}

pub(crate) async fn siracusa_map_avg_option_select(
    ctx: PostContext<'_>,
    req: request::SiracusaMapAvgOptionSelectRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act21Side {
            group_id: req.group_id,
            command: Act21SideCommand::AvgOptionSelect {
                task_id: req.task_id,
                option_id: req.option_id,
            },
        })
        .await
}

pub(crate) async fn siracusa_map_avg_task_finish(
    ctx: PostContext<'_>,
    req: request::SiracusaMapAvgTaskFinishRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act21Side {
            group_id: req.group_id,
            command: Act21SideCommand::AvgTaskFinish { task_id: req.task_id },
        })
        .await
}

pub(crate) async fn siracusa_map_card_select(
    ctx: PostContext<'_>,
    req: request::SiracusaMapCharCardSelectRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act21Side {
            group_id: req.group_id,
            command: Act21SideCommand::CardSelect { card_id: req.card_id.unwrap_or_default() },
        })
        .await
}

pub(crate) async fn siracusa_map_opera_comment_like(
    ctx: PostContext<'_>,
    req: request::SiracusaMapOperaCommentLikeRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act21Side {
            group_id: req.group_id,
            command: Act21SideCommand::OperaCommentLike {
                opera_id: req.opera_id,
                comment_id: req.comment_id,
            },
        })
        .await
}

pub(crate) async fn siracusa_map_task_ring_gain_reward(
    ctx: PostContext<'_>,
    req: request::SiracusaTaskRingGainRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act21Side {
            group_id: req.group_id,
            command: Act21SideCommand::TaskRingGainReward { task_ring_id: req.task_ring_id },
        })
        .await
}
