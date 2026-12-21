use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;
use crate::server::bad_request;

crate::bindings::player_commands! {
    sync_normal_gacha(_: request::SyncNormalGachaRequest) =>
        player_ops::recruit::RecruitSync {};
    finish_normal_gacha(req: request::FinishNormalGachaRequest) =>
        player_ops::recruit::RecruitFinish { slot_id: req.slot_id };
    cancel_normal_gacha(req: request::CancelNormalGachaRequest) =>
        player_ops::recruit::RecruitCancel { slot_id: req.slot_id };
    buy_recruit_slot(req: request::BuyRecruitSlotRequest) =>
        player_ops::recruit::RecruitBuySlot { slot_id: req.slot_id };
    refresh_tags(req: request::RefreshTagsGachaRequest) =>
        player_ops::recruit::RecruitRefreshTags { slot_id: req.slot_id };
}

pub(crate) async fn normal_gacha(
    ctx: PostContext<'_>,
    req: request::NormalGachaRequest,
) -> PlayerResponse {
    // 特殊招募池不属于普通标签。
    if !matches!(req.special_tag_id, None | Some(-1 | 0)) {
        return bad_request();
    }
    ctx.player()
        .execute(player_ops::recruit::RecruitNormal {
            slot_id: req.slot_id,
            tag_list: req.tag_list,
            duration: req.duration,
        })
        .await
}

pub(crate) async fn boost_normal_gacha(
    ctx: PostContext<'_>,
    req: request::BoostNormalGachaRequest,
) -> PlayerResponse {
    if req.buy.is_some_and(|buy| buy != 0) {
        return bad_request();
    }

    ctx.player()
        .execute(player_ops::recruit::RecruitBoost {
            slot_id: req.slot_id,
        })
        .await
}
