use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::bad_request;
use crate::server::PostContext;

crate::bindings::forward_commands! {
    recruit;
    request {
        sync_normal_gacha, cancel_normal_gacha, buy_recruit_slot,
    }
}

crate::bindings::player_commands! {
    finish_normal_gacha(request::FinishNormalGachaRequest => player_ops::recruit::RecruitFinish { slot_id });
    refresh_tags(request::RefreshTagsGachaRequest => player_ops::recruit::RecruitRefreshTags { slot_id });
    normal_gacha(req: request::NormalGachaRequest) prepare {
        // 特殊招募池不属于普通标签。
        if !matches!(req.special_tag_id, None | Some(-1 | 0)) {
            return bad_request();
        }
    } => player_ops::recruit::RecruitNormal {
        slot_id: req.slot_id,
        tag_list: req.tag_list,
        duration: req.duration,
    };
    boost_normal_gacha(req: request::BoostNormalGachaRequest) prepare {
        if req.buy.is_some_and(|buy| buy != 0) {
            return bad_request();
        }
    } => player_ops::recruit::RecruitBoost {
        slot_id: req.slot_id,
    };
}
