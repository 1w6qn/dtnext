use dtnext_shard::player_ops;

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

crate::server::bindings::forward_commands! {
    recruit => request;
    [player_ops::recruit] {
        normal_gacha as RecruitNormal,
        boost_normal_gacha as RecruitBoost,
        finish_normal_gacha as RecruitFinish,
        refresh_tags as RecruitRefreshTags,
    }
}
