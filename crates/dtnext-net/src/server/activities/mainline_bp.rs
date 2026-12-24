use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{MainlineBp, MainlineBpClaim};

crate::bindings::player_commands! {
    reward_milestone(req: request::MainlineBpRewardMilestoneRequest) => MainlineBp {
        activity_id: req.activity_id,
        claim: MainlineBpClaim::Milestone(req.milestone_id),
    };
    reward_all(req: request::MainlineBpRewardAllRequest) => MainlineBp {
        activity_id: req.activity_id,
        claim: MainlineBpClaim::All(req.inf_milestone_cnt),
    };
    reward_inf(req: request::MainlineBpRewardInfRequest) => MainlineBp {
        activity_id: req.activity_id,
        claim: MainlineBpClaim::Infinite(req.inf_milestone_cnt),
    };
}
