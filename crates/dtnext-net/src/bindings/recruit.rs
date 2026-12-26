use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::bad_request;
use crate::server::PostContext;

crate::bindings::forward_commands! {
    recruit => request {
        normal_gacha(req) prepare {
            // 特殊招募池不属于普通标签。
            if !matches!(req.special_tag_id, None | Some(-1 | 0)) {
                return bad_request();
            }
        } => player_ops::recruit::RecruitNormal {
            slot_id: req.slot_id,
            tag_list: req.tag_list,
            duration: req.duration,
        };
        boost_normal_gacha(req) prepare {
            if req.buy.is_some_and(|buy| buy != 0) {
                return bad_request();
            }
        } => player_ops::recruit::RecruitBoost {
            slot_id: req.slot_id,
        };
    };
    [player_ops::recruit] {
        finish_normal_gacha as RecruitFinish,
        refresh_tags as RecruitRefreshTags,
    }
}
