use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_shard::player_ops::activity::{ActivityMissionClaim, ConfirmActivityMission};

crate::server::bindings::forward_commands! {
    activity_missions;
    [ConfirmActivityMission { claim: ActivityMissionClaim() }] {
        confirm_mission as Single,
        confirm_mission_group as Group,
        confirm_mission_list as List,
    }
}
