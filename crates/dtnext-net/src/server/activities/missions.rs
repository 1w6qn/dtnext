use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_shard::player_ops::activity::{ActivityMissionClaim, ConfirmActivityMission};

crate::bindings::forward_commands! {
    activity_missions {
        confirm_mission(req) => ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::Single(req.mission_id),
        };
        confirm_mission_group(req) => ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::Group(req.group_id),
        };
        confirm_mission_list(req) => ConfirmActivityMission {
            activity_id: req.activity_id,
            claim: ActivityMissionClaim::List(req.mission_ids),
        };
    };
}
