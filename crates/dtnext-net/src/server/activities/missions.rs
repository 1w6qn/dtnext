use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{
    ActivityMissionClaim, ClaimCollectionRewards, ConfirmActivityMission,
};

crate::bindings::player_commands! {
    confirm_mission(req: request::ActivityConfirmMissionRequest) => ConfirmActivityMission {
        activity_id: req.activity_id,
        claim: ActivityMissionClaim::Single(req.mission_id),
    };
    confirm_mission_group(req: request::ActivityConfirmMissionGroupRequest) => ConfirmActivityMission {
        activity_id: req.activity_id,
        claim: ActivityMissionClaim::Group(req.group_id),
    };
    confirm_mission_list(req: request::ActivityMissionCheckRequest) => ConfirmActivityMission {
        activity_id: req.activity_id,
        claim: ActivityMissionClaim::List(req.mission_ids),
    };
    get_collection_reward(req: request::ActivityGetCollectionRewardRequest) => ClaimCollectionRewards {
        activity_id: req.activity_id,
        index: req.index,
    };
}
