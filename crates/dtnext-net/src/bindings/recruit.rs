use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;
use crate::server::bad_request;

pub(crate) async fn sync_normal_gacha(
    ctx: PostContext<'_>,
    _req: request::SyncNormalGachaRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::recruit::RecruitSync {})
        .await
}

pub(crate) async fn finish_normal_gacha(
    ctx: PostContext<'_>,
    req: request::FinishNormalGachaRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::recruit::RecruitFinish {
            slot_id: req.slot_id,
        })
        .await
}

pub(crate) async fn normal_gacha(
    ctx: PostContext<'_>,
    req: request::NormalGachaRequest,
) -> PlayerResponse {
    // 特殊招募池不属于普通标签；尚无活动规则时明确拒绝而非忽略。
    if !matches!(req.special_tag_id.unwrap_or(0), -1 | 0) {
        return bad_request();
    }
    let (slot_id, tag_list, duration) = (req.slot_id, req.tag_list, req.duration);

    ctx.player()
        .execute(player_ops::recruit::RecruitNormal {
            slot_id,
            tag_list,
            duration,
        })
        .await
}

pub(crate) async fn boost_normal_gacha(
    ctx: PostContext<'_>,
    req: request::BoostNormalGachaRequest,
) -> PlayerResponse {
    if req.buy.unwrap_or(0) != 0 {
        return bad_request();
    }

    ctx.player()
        .execute(player_ops::recruit::RecruitBoost {
            slot_id: req.slot_id,
        })
        .await
}

pub(crate) async fn cancel_normal_gacha(
    ctx: PostContext<'_>,
    req: request::CancelNormalGachaRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::recruit::RecruitCancel {
            slot_id: req.slot_id,
        })
        .await
}

pub(crate) async fn buy_recruit_slot(
    ctx: PostContext<'_>,
    req: request::BuyRecruitSlotRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::recruit::RecruitBuySlot {
            slot_id: req.slot_id,
        })
        .await
}

pub(crate) async fn refresh_tags(
    ctx: PostContext<'_>,
    req: request::RefreshTagsGachaRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::recruit::RecruitRefreshTags {
            slot_id: req.slot_id,
        })
        .await
}
